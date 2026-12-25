(() => {
  'use strict';
  // The workflow editor's graph. Every gesture edits the draft, which is the form's own fields
  // (a ticked need, a card, a name), and the graph is drawn again by the server from that draft
  // (`POST /workflows/SLUG/preview`). Nothing is saved here: Save is the form's.
  const drawing = document.querySelector('[data-dag]')?.parentElement;
  const form = drawing?.closest('form[data-draft]');
  if (!drawing || !form) return;

  const BLANK = 'new';
  const LEAST_DRAG = 6;
  const twins = new WeakMap();
  const made = new WeakSet();
  const toast = form.querySelector('[data-toast]');
  // The stage page's graph region holds `data-effects` when the page is drawn; a refused preview (422) draws
  // only its errors there, so this is read once, here, and not from the markup of the moment.
  const stagePage = !!form.querySelector('[data-effects]');
  const addButton = form.querySelector('button[name=add_stage]');
  const dropButton = form.querySelector('button[name=remove_need]');
  const afterDraw = [];
  let chosen = null;
  let revealed = null;
  let drag = null;
  let held = false;
  let timer = 0;
  let serial = 0;
  let request = null;

  const field = (card, name) => card.querySelector(`[name=${name}]`);
  const keyOf = card => field(card, 'stage_key').value;
  const nameOf = card => field(card, 'stage_name').value.trim();
  const isBlank = card => keyOf(card) === BLANK;
  const live = () => [...form.querySelectorAll('input[name=stage_key]')]
    .map(input => input.closest('li')).filter(card => card && !card.hidden);
  const stagesOf = () => live().filter(card => !isBlank(card));
  const targetsOf = () => live().filter(card => !isBlank(card) || nameOf(card));
  const cardOf = key => live().find(card => keyOf(card) === key);
  const boxFor = value => [...form.querySelectorAll('input[name=need]')].find(box => box.value === value);
  const nodeOf = key => [...drawing.querySelectorAll('[data-dag-node]')].find(node => node.getAttribute('data-dag-node') === key);
  const mark = (element, on) => (on ? element.setAttribute('aria-current', 'true') : element.removeAttribute('aria-current'));
  const say = text => toast?.replaceChildren(text);
  const touch = () => form.setAttribute('data-unsaved', '');

  function caption(card) {
    const name = nameOf(card);
    if (name) return name;
    const at = stagesOf().indexOf(card);
    return at >= 0 ? `Stage ${at + 1}` : 'New stage';
  }

  // The needs of the draft: a stage key and the keys it needs.
  function needs() {
    const edges = new Map();
    for (const box of form.querySelectorAll('input[name=need]:checked')) {
      const [to, from] = box.value.split(':');
      edges.set(to, [...(edges.get(to) || []), from]);
    }
    return edges;
  }

  // Whether `start` needs `goal`, directly or through other stages.
  function depends(start, goal) {
    const edges = needs();
    const seen = new Set();
    const todo = [start];
    while (todo.length) {
      const key = todo.pop();
      if (key === goal) return true;
      if (seen.has(key)) continue;
      seen.add(key);
      todo.push(...(edges.get(key) || []));
    }
    return false;
  }

  function chip(value) {
    const label = document.createElement('label');
    const box = document.createElement('input');
    box.type = 'checkbox';
    box.name = 'need';
    box.value = value;
    label.append(box, document.createElement('span'));
    return label;
  }

  // Titles, row buttons and the chips of every card, from the cards' order and names.
  function sync() {
    const stages = stagesOf();
    const targets = targetsOf();
    // The stage page keeps the one named stage of a todo: the server draws its "✕" disabled, and so it
    // stays through every redraw of the cards.
    const keepOne = stagePage && targets.filter(nameOf).length < 2;
    for (const card of live()) {
      const number = stages.indexOf(card) + 1;
      if (number) {
        const title = card.querySelector('strong');
        if (title) title.textContent = `Stage ${number}`;
        card.querySelector('[role=group]')?.setAttribute('aria-label', `Stage ${number}`);
        for (const button of card.querySelectorAll('button[name=action]')) {
          const action = button.value;
          button.setAttribute('aria-label', action === 'remove' ? `Remove stage ${number}` : `Move stage ${number} ${action}`);
          button.disabled = (action === 'up' && number === 1) || (action === 'down' && number === stages.length)
            || (action === 'remove' && keepOne && !!nameOf(card));
        }
      }
      chips(card, targets.filter(other => other !== card));
    }
  }

  function chips(card, others) {
    const set = card.querySelector('fieldset');
    if (!set) return;
    const key = keyOf(card);
    const have = new Map([...set.querySelectorAll('input[name=need]')].map(box => [box.value, box.closest('label')]));
    for (const note of set.querySelectorAll(':scope > span')) note.remove();
    const wanted = others.map(other => {
      const value = `${key}:${keyOf(other)}`;
      const label = have.get(value) || chip(value);
      have.delete(value);
      label.querySelector('span').textContent = caption(other);
      return label;
    });
    for (const gone of have.values()) gone.remove();
    wanted.forEach((label, at) => {
      const now = set.querySelectorAll('label')[at];
      if (now !== label) set.insertBefore(label, now || null);
    });
    if (!wanted.length) {
      const note = document.createElement('span');
      note.textContent = 'No other stages yet';
      set.append(note);
    }
  }

  // A card to copy for a new stage, taken before the editor script has changed its fields.
  const source = live().find(isBlank) || live()[0];
  const list = source?.parentElement;
  const template = source?.cloneNode(true);

  function fresh() {
    const card = template.cloneNode(true);
    card.removeAttribute('id');
    card.hidden = false;
    for (const label of card.querySelectorAll('fieldset label')) label.remove();
    for (const part of card.querySelectorAll('input, textarea')) {
      if (part.name === 'stage_key') continue;
      part.value = '';
      if (part.localName === 'textarea') part.textContent = '';
    }
    for (const part of card.querySelectorAll('details')) part.open = false;
    for (const part of card.querySelectorAll('summary span')) part.textContent = '';
    for (const part of card.querySelectorAll('[role=group], button')) part.hidden = false;
    for (const button of card.querySelectorAll('button')) {
      button.removeAttribute('form');
      button.removeAttribute('disabled');
      button.type = 'button';
    }
    made.add(card);
    return card;
  }

  function freeKey() {
    const used = new Set([...form.querySelectorAll('input[name=stage_key]')].map(input => input.value));
    let n = 1;
    while (used.has(`new-${n}`)) n += 1;
    return `new-${n}`;
  }

  function addStage(prerequisites) {
    if (!template) return null;
    const card = fresh();
    const key = freeKey();
    field(card, 'stage_key').value = key;
    field(card, 'stage_name').value = 'New stage';
    const blank = live().find(isBlank);
    if (blank) blank.before(card);
    else list.append(card);
    sync();
    for (const from of prerequisites) {
      const box = boxFor(`${key}:${from}`);
      if (box) box.checked = true;
    }
    touch();
    redraw(0);
    card.scrollIntoView?.({block: 'nearest'});
    field(card, 'stage_name').focus();
    field(card, 'stage_name').select?.();
    return card;
  }

  function move(card, step, action) {
    const stages = stagesOf();
    const other = stages[stages.indexOf(card) + step];
    if (!other) return;
    if (step < 0) other.before(card);
    else other.after(card);
    sync();
    touch();
    redraw(0);
    const wanted = [...card.querySelectorAll('button[name=action]')];
    (wanted.find(b => b.value === action && !b.disabled) || wanted.find(b => !b.disabled))?.focus();
  }

  function remove(card) {
    if (targetsOf().length < 2) {
      say('A workflow needs at least one stage');
      return;
    }
    const at = live().indexOf(card);
    if (made.has(card)) {
      card.remove();
    } else {
      // The row stays in the form with no name, as the server ignores such a row, so that the
      // ids of the saved stages that are still there keep their places.
      field(card, 'stage_name').value = '';
      for (const box of card.querySelectorAll('input[name=need]')) box.checked = false;
      card.hidden = true;
    }
    if (chosen) choose(null);
    sync();
    touch();
    redraw(0);
    const next = live()[Math.min(at, live().length - 1)];
    if (next) field(next, 'stage_name').focus();
  }

  function connect(to, from) {
    if (to === from) return;
    const box = boxFor(`${to}:${from}`);
    const [a, b] = [cardOf(to), cardOf(from)];
    if (!box || !a || !b) return;
    if (box.checked) {
      say(`${caption(a)} already needs ${caption(b)}`);
      return;
    }
    if (depends(from, to)) {
      say(`${caption(a)} cannot need ${caption(b)}: ${caption(b)} already depends on ${caption(a)}`);
      return;
    }
    box.checked = true;
    touch();
    redraw(0);
  }

  function reveal(key) {
    const card = cardOf(key);
    if (!card) return;
    revealed = key;
    for (const other of live()) mark(other, other === card);
    for (const node of drawing.querySelectorAll('[data-dag-node]')) mark(node, node.getAttribute('data-dag-node') === key);
    card.scrollIntoView?.({block: 'center'});
    field(card, 'stage_name').focus({preventScroll: true});
  }

  // After a draw that failed the picture shows an older draft. `aria-busy` on its region says so
  // (the page dims it), and until a draw succeeds none of its lines or ports takes a gesture.
  const outdated = () => drawing.getAttribute('aria-busy') === 'true';

  function choose(value, focus) {
    if (value && outdated()) return;
    chosen = value;
    for (const edge of drawing.querySelectorAll('[data-dag-edge]')) {
      const on = edge.getAttribute('data-dag-edge') === value;
      mark(edge, on);
      if (on && focus) edge.focus();
    }
    if (dropButton) dropButton.hidden = !value;
  }

  function dropEdge() {
    if (!chosen) return;
    const box = boxFor(chosen);
    const [to] = chosen.split(':');
    if (box) box.checked = false;
    choose(null);
    touch();
    afterDraw.push(() => nodeOf(to)?.focus());
    redraw(0);
  }

  // The size of a picture in the units of its lines, whatever size it is drawn at: the server
  // draws it at that size, and `fit` keeps it in a viewBox once it draws it larger or smaller.
  function sizeOf(svg) {
    const box = (svg.getAttribute('viewBox') || '').trim().split(/[\s,]+/).map(Number);
    if (box.length === 4 && box[2] > 0 && box[3] > 0) return [box[2], box[3]];
    return [Number(svg.getAttribute('width')) || 0, Number(svg.getAttribute('height')) || 0];
  }

  function inside(element) {
    const style = getComputedStyle(element);
    return element.clientWidth - (parseFloat(style.paddingLeft) || 0) - (parseFloat(style.paddingRight) || 0);
  }

  // The width that a picture may have: its column, and never more than the form, which a picture
  // of its own width would stretch on a narrow page.
  function room() {
    const inner = inside(form);
    const column = inside(drawing);
    return Math.min(column > 0 ? column : inner, inner > 0 ? inner : Infinity);
  }

  // How much larger than its own size a picture may be drawn where the column is tall (the
  // two-column page), so that a small workflow does not sit in a corner of a wide column.
  const GROW = 1.5;

  // A picture wider than its room loses its width, so that the page's style shrinks it to the
  // column (a rule cannot name the camel-cased viewBox, only an absent width). A narrower one is
  // drawn up to GROW times larger, by the room and the height of the column.
  function fit() {
    const svg = drawing.querySelector('[data-dag]');
    if (!svg) return;
    const [width, height] = sizeOf(svg);
    const space = room();
    if (!(width > 0) || !(space > 0)) return;
    const wide = typeof matchMedia === 'function' && matchMedia('(min-width: 1280px)').matches;
    const high = (drawing.clientHeight || Infinity) / height;
    const scale = wide ? Math.max(1, Math.min(GROW, space / width, high)) : 1;
    if (width > space) {
      svg.setAttribute('viewBox', `0 0 ${width} ${height}`);
      svg.removeAttribute('width');
      svg.removeAttribute('height');
    } else if (scale > 1.02) {
      svg.setAttribute('viewBox', `0 0 ${width} ${height}`);
      svg.setAttribute('width', String(Math.floor(width * scale)));
      svg.setAttribute('height', String(Math.floor(height * scale)));
    } else {
      svg.removeAttribute('viewBox');
      svg.setAttribute('width', String(width));
      svg.setAttribute('height', String(height));
    }
  }

  // The nodes and lines of a fresh picture can be reached, chosen and dropped.
  function decorate() {
    fit();
    for (const node of drawing.querySelectorAll('[data-dag-node]')) {
      node.setAttribute('tabindex', '0');
      node.setAttribute('role', 'button');
      node.setAttribute('aria-label', node.querySelector('text')?.textContent || '');
      mark(node, node.getAttribute('data-dag-node') === revealed);
    }
    let found = false;
    for (const edge of drawing.querySelectorAll('[data-dag-edge]')) {
      const value = edge.getAttribute('data-dag-edge');
      const [to, from] = value.split(':');
      const [a, b] = [cardOf(to), cardOf(from)];
      edge.setAttribute('tabindex', '-1');
      edge.setAttribute('role', 'button');
      edge.setAttribute('aria-label', a && b ? `${caption(a)} needs ${caption(b)}` : value);
      mark(edge, value === chosen);
      found = found || value === chosen;
      // A wide line that shows nothing, to hit with a pointer.
      const hit = edge.cloneNode(false);
      for (const name of ['data-dag-edge', 'class', 'marker-end', 'tabindex', 'role', 'aria-label', 'aria-current']) hit.removeAttribute(name);
      hit.setAttribute('fill', 'none');
      hit.setAttribute('stroke', 'transparent');
      hit.setAttribute('stroke-width', '14');
      hit.setAttribute('cursor', 'pointer');
      twins.set(hit, edge);
      edge.after(hit);
    }
    if (chosen && !found) choose(null);
  }

  async function run() {
    const mine = ++serial;
    request?.abort();
    request = new AbortController();
    try {
      const response = await fetch(`${form.getAttribute('action')}/preview`, {
        method: 'POST', body: new URLSearchParams(new FormData(form)), redirect: 'error', signal: request.signal,
      });
      if (response.status !== 200 && response.status !== 422) throw Error();
      const html = await response.text();
      if (mine !== serial) return;
      drawing.removeAttribute('aria-busy');
      drawing.innerHTML = html;
      decorate();
      for (const done of afterDraw.splice(0)) done();
    } catch {
      if (mine !== serial) return;
      choose(null);
      drawing.setAttribute('aria-busy', 'true');
      say('The graph was not updated');
    }
  }

  function redraw(delay) {
    clearTimeout(timer);
    timer = setTimeout(run, delay);
  }

  function stop() {
    drag?.line?.remove();
    drag = null;
    document.removeEventListener('pointermove', dragMove);
    document.removeEventListener('pointerup', dragEnd);
    document.removeEventListener('pointercancel', dragEnd);
    document.removeEventListener('keydown', dragKey);
  }

  function dragMove(event) {
    if (!drag) return;
    if (!drag.moved && Math.hypot(event.clientX - drag.x, event.clientY - drag.y) < LEAST_DRAG) return;
    drag.moved = true;
    const area = drag.svg.getBoundingClientRect();
    // Pixels on the screen to units of the picture, which may be drawn smaller than it is.
    const unit = area.width > 0 ? sizeOf(drag.svg)[0] / area.width || 1 : 1;
    const put = (name, from, to) => drag.line.setAttribute(name, String((from - to) * unit));
    if (!drag.line) {
      drag.line = document.createElementNS(drag.svg.namespaceURI, 'line');
      drag.svg.append(drag.line);
      put('x1', drag.at.x, area.left);
      put('y1', drag.at.y, area.top);
    }
    put('x2', event.clientX, area.left);
    put('y2', event.clientY, area.top);
  }

  function dragKey(event) {
    if (event.key === 'Escape') stop();
  }

  function dragEnd(event) {
    const {from, moved} = drag || {};
    stop();
    if (!moved || event.type === 'pointercancel') return;
    held = true;
    setTimeout(() => { held = false; }, 0);
    const target = document.elementFromPoint(event.clientX, event.clientY);
    const node = target?.closest('[data-dag-node]');
    if (node) {
      connect(node.getAttribute('data-dag-node'), from);
    } else if (target && drawing.contains(target) && !twins.has(target) && !target.closest('[data-dag-edge]')) {
      addStage([from]);
    }
  }

  drawing.addEventListener('pointerdown', event => {
    const port = event.target.closest?.('[data-dag-port]');
    if (!port || event.button > 0 || drag || outdated()) return;
    event.preventDefault();
    const box = port.getBoundingClientRect();
    drag = {
      from: port.getAttribute('data-dag-port'), svg: port.closest('[data-dag]'), x: event.clientX, y: event.clientY,
      at: {x: box.left + box.width / 2, y: box.top + box.height / 2}, line: null, moved: false,
    };
    document.addEventListener('pointermove', dragMove);
    document.addEventListener('pointerup', dragEnd);
    document.addEventListener('pointercancel', dragEnd);
    document.addEventListener('keydown', dragKey);
  });

  drawing.addEventListener('click', event => {
    if (held) return;
    const target = event.target;
    const edge = twins.get(target) || target.closest?.('[data-dag-edge]');
    const node = target.closest?.('[data-dag-node]');
    if (edge) choose(edge.getAttribute('data-dag-edge'), true);
    else if (node) reveal(node.getAttribute('data-dag-node'));
    else choose(null);
  });

  drawing.addEventListener('keydown', event => {
    const node = event.target.closest?.('[data-dag-node]');
    if (node && (event.key === 'Enter' || event.key === ' ')) {
      event.preventDefault();
      reveal(node.getAttribute('data-dag-node'));
    } else if (chosen && (event.key === 'Delete' || event.key === 'Backspace')) {
      event.preventDefault();
      dropEdge();
    } else if (event.key === 'Escape') {
      choose(null);
    }
  });

  // The row buttons of a stage that the page can post on their own are forms; with this script
  // they edit the draft instead, like the lines do.
  form.addEventListener('click', event => {
    const button = event.target.closest?.('button[name=action]');
    const card = button?.closest('li');
    if (!button || !card) return;
    event.preventDefault();
    if (button.value === 'remove') remove(card);
    else move(card, button.value === 'up' ? -1 : 1, button.value);
  });

  form.addEventListener('change', event => {
    if (!event.target.matches?.('input[name=need]')) return;
    touch();
    redraw(0);
  });

  form.addEventListener('input', event => {
    if (!event.target.matches?.('input[name=stage_name]')) return;
    sync();
    redraw(300);
  });

  window.addEventListener('resize', fit);
  addButton?.addEventListener('click', () => addStage([]));
  dropButton?.addEventListener('click', dropEdge);

  // Rows that the page drew without buttons of their own (a refused form drawn again).
  for (const card of stagesOf()) {
    for (const button of card.querySelectorAll('button[name=action][hidden]')) button.hidden = false;
  }
  if (addButton && template) addButton.hidden = false;
  decorate();
})();
