// WP-118b: the browser checks of M9. Chromium over the DevTools pipe, no npm, no network.
// Usage: node browser.mjs CONFIG.json (written by browser.rs: the `browser_m9` checks), or
// node browser.mjs ORIGIN PROFILE OUTPUT BODY_ID BODY_FILE (the v1.1 checks of `dashboard_screenshots`).
//
// Rules of this file:
//  * Every check is named and independent; a failure is collected and reported at the end, so one
//    failure does not hide another. A check asserts the contract of DESIGN.md §10.3 and §11, not
//    what the pages happen to do.
//  * What a check tests is driven with real input (key, mouse, touch, drag, insertText over the
//    protocol). Evaluating script in the page only reads state or sets a viewport.
//  * Markup is found by data- hooks, roles, labels and form names; the only classes used are
//    CodeMirror's own (`cm-`) inside the editor's shadow root.
//  * Waits are on conditions, never on a fixed time. A slow or failing asset or response is made
//    with Fetch interception, not with a changed server.
import assert from 'node:assert/strict';
import {spawn} from 'node:child_process';
import {createHash} from 'node:crypto';
import {mkdir, mkdtemp, readFile, rm, writeFile} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {setTimeout as delay} from 'node:timers/promises';


async function legacyV11(origin, profile, output, bodyId, bodyFile) {

const chrome = spawn(process.env.CHROME_BIN || '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome', [
  '--headless', '--remote-debugging-pipe', `--user-data-dir=${profile}`, '--disable-background-networking',
  '--no-first-run', '--disable-component-update', '--disable-sync', '--no-proxy-server',
  '--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1, EXCLUDE localhost', 'about:blank'
], {stdio: ['ignore', 'ignore', 'ignore', 'pipe', 'pipe']});
const pending = new Map();
const closed = new Promise(resolve => chrome.once('close', resolve));
function disconnected(error) {
  for (const settle of pending.values()) settle({error: {message: error.message}});
}
chrome.on('error', disconnected);
chrome.stdio[3].on('error', disconnected);
chrome.on('exit', () => disconnected(Error('Chrome exited')));
let serial = 0;
let buffer = '';
chrome.stdio[4].setEncoding('utf8').on('data', chunk => {
  const parts = (buffer + chunk).split('\0');
  buffer = parts.pop();
  for (const part of parts) {
    const packet = JSON.parse(part);
    pending.get(packet.id)?.(packet);
  }
});
function call(method, params = {}, sessionId) {
  const id = ++serial;
  return new Promise((resolve, reject) => {
    const timeout = setTimeout(() => reject(Error(`timeout: ${method} ${params.url || ''}`)), 10000);
    pending.set(id, packet => {
      clearTimeout(timeout);
      pending.delete(id);
      if (packet.error) reject(Error(JSON.stringify(packet.error)));
      else resolve(packet.result);
    });
    chrome.stdio[3].write(JSON.stringify({id, method, params, sessionId}) + '\0');
  });
}
async function tab(newWindow = true) {
  const {targetId} = await call('Target.createTarget', {url: 'about:blank', newWindow});
  const {sessionId} = await call('Target.attachToTarget', {targetId, flatten: true});
  const send = (method, params) => call(method, params, sessionId);
  // The simultaneous phone and laptop readers each have a visible viewport.
  if (newWindow) await send('Emulation.setFocusEmulationEnabled', {enabled:true});
  async function js(expression) {
    const {result, exceptionDetails} = await send('Runtime.evaluate', {expression, returnByValue: true});
    if (exceptionDetails) throw Error(exceptionDetails.exception?.description || exceptionDetails.text);
    return result.value;
  }
  async function until(expression) {
    for (let i = 0; i < 100; ++i) {
      if (await js(expression)) return;
      await delay(80);
    }
    throw Error(`timeout at ${await js('location.href')}: ${expression}`);
  }
  async function go(path) {
    const nav = await send('Page.navigate', {url: origin + path});
    assert.ok(!nav.errorText, `${origin}${path}: ${nav.errorText}`);
    await until(`location.pathname + location.search === ${JSON.stringify(path)} && document.readyState === 'complete'`);
    assert.equal(await js(`performance.getEntriesByType('navigation')[0].responseStatus`), 200, path);
  }
  return {js, until, go, send, targetId};
}

const measure = `(() => {
  const controls = [...document.querySelectorAll('button,input:not([type=hidden]),select,textarea,summary,a[href]')]
    .filter(el => el.checkVisibility());
  const native = el => el.matches('input:is([type=checkbox],[type=radio])');
  const rects = controls.map(el => (native(el) ? el.closest('label') : el).getBoundingClientRect());
  const checkboxes = controls.filter(native).every(el => {
    const {width,height} = el.getBoundingClientRect(); return width < 24 && height < 24;
  });
  // v1.3 (D39): the compact bottom bar is Board, Items and New.
  const tabs = [...document.querySelectorAll('main ~ nav[aria-label=Dashboard] a')].filter(el => el.checkVisibility());
  const main = document.querySelector('main');
  return {checkboxes, coarse: matchMedia('(pointer:coarse)').matches, width: document.documentElement.scrollWidth, overflow: main.scrollWidth - main.clientWidth,
    undersized: controls.flatMap((el,i) => {
      const {width,height} = rects[i], min = matchMedia('(pointer:coarse)').matches ? 44 : 24;
      return width < min || height < min ? [[el.tagName, el.name || el.textContent.trim().slice(0,60), width,height]] : [];
    }),
    tabs: tabs.length === (location.pathname === '/login' || innerWidth >= 900 ? 0 : 3) && tabs.every(a => {const r = a.getBoundingClientRect(); return a.contains(document.elementFromPoint(r.x+r.width/2,r.y+r.height/2))}),
    fonts: controls.filter(el => el.matches('input,select,textarea')).every(el => parseFloat(getComputedStyle(el).fontSize) >= 16)};
})()`;
const item = '/items/01M9SY6DNVZS8JAG15ZS5YMNRZ';
const action = `${item}/stages/p7m2xa`;
const select = `document.querySelector('form[action="${action}"] select')`;
const hash = `document.querySelector('form[data-draft] [name=hash]').value`;
const failures = new Set();
const knownLegacy = new Set();
const phoneNotes = new Set();
// B142-2 (known red): with a script, Items says "changed elsewhere" where §10.2 and §11 want its list replaced live.
const liveMissed = `!!document.querySelector('[data-message]')?.textContent.includes('changed elsewhere')`;
const j = JSON.stringify;
// v1.3 (D40): Tree, Todos and Search are one page, Items; the old addresses are 302s to it.
const todos = '/items?kind=todo&state=open&sort=due';
const capture = new Map([['/board','board'],[item,'item'],[todos,'todos'],['/items','tree'],[item+'/edit','edit']]);
try {
  await mkdir(output, {recursive: true});
  const phone = await tab();
  await phone.send('Emulation.setScriptExecutionDisabled', {value: true});
  await phone.go('/login');
  await phone.js(`document.querySelector('[name=name]').value='browser'; document.querySelector('[name=password]').value='fake-invalid'; document.querySelector('button').click()`);
  await phone.until(`document.querySelector('[role=alert]') && document.readyState === 'complete'`);
  assert.ok(await phone.js(`document.querySelector('[name=name]').value === 'browser' && document.querySelector('[name=password]').value === ''`));
  await phone.js(`document.querySelector('[name=name]').value='browser'; document.querySelector('[name=password]').value='fake-test-password'; document.querySelector('button').click()`);
  await phone.until(`location.pathname === '/items' && document.readyState === 'complete'`);
  const storedBody = async () => (await readFile(bodyFile, 'utf8')).split('\n+++\n\n')[1];
  const originalBody = await storedBody();
  assert.ok(originalBody.startsWith('\nleft\0') && originalBody.includes('\rsolo\r\n'));
  const bodyPath = '/items/' + bodyId;
  await phone.go(bodyPath + '/edit');
  await phone.js(`document.querySelector('textarea').value = '**Unsaved preview**'; document.querySelector('button[value=preview]').click()`);
  await phone.until(`[...document.querySelectorAll('section strong')].some(el => el.textContent === 'Unsaved preview')`);
  assert.equal(await storedBody(), originalBody);
  await phone.go(bodyPath + '/edit');
  await phone.js(`document.querySelector('[name=title]').value = 'Body byte check'; document.querySelector('form[data-draft] button').click()`);
  await phone.until(`document.querySelector('main h1')?.textContent === 'Body byte check'`);
  assert.equal(await storedBody(), originalBody);
  await phone.go(bodyPath + '/edit');
  await phone.js(`const body = document.querySelector('textarea'); body.value = body.value.replace('\\\\0', '�'); document.querySelector('form[data-draft] button').click()`);
  await phone.until(`location.pathname === '${bodyPath}'`);
  assert.equal(await storedBody(), originalBody.replace('\0', '�').replace(/\r\n?/g, '\n'));
  await phone.go(bodyPath + '/edit');
  const columns = ['Area', 'Owner', 'Date', 'Status', 'Ticket', 'Budget', 'Notes', 'Result'];
  const wideTable = [columns, columns.map(() => '---'), columns.map(c => '[' + c + '](/tree)')]
    .map(row => '| ' + row.join(' | ') + ' |').join('\n');
  await phone.js(`document.querySelector('[name=title]').value = 'unbroken'.repeat(22);
    document.querySelector('textarea').value = ${JSON.stringify(wideTable)}; document.querySelector('form[data-draft] button').click()`);
  await phone.until(`location.pathname === '${bodyPath}' && document.readyState === 'complete' && document.querySelector('[aria-label=Description] table')`);
  await phone.send('Emulation.setDeviceMetricsOverride', {width: 320, height: 844, deviceScaleFactor: 1, mobile: true});
  await phone.send('Emulation.setTouchEmulationEnabled', {enabled: true});
  const table = await phone.js(`(() => {
    const region = document.querySelector('[aria-label=Description] table').closest('[tabindex]');
    region.focus(); region.scrollLeft = region.scrollWidth;
    const links = region.querySelectorAll('a');
    const last = links[links.length - 1].getBoundingClientRect();
    return {viewport: document.documentElement.scrollWidth, markdown: region.parentElement.scrollWidth - region.parentElement.clientWidth,
      visible: region.clientWidth, content: region.scrollWidth, moved: region.scrollLeft, focused: region === document.activeElement,
      hint: region.previousElementSibling.checkVisibility() && region.previousElementSibling.textContent.includes('Scroll sideways'), columns: links.length,
      reachable: last.right <= region.getBoundingClientRect().right && last.width >= 44 && last.height >= 44};
  })()`);
  assert.ok(table.viewport === 320 && table.markdown === 0 && table.moved > 0 && table.focused && table.hint && table.columns === 8 && table.reachable, JSON.stringify(table));
  console.log(`320px native table: ${table.visible}px visible, ${table.content}px of columns; last link reachable`);
  for (const width of [320, 390, 768, 899, 900, 1280]) {
    for (const scheme of ['light', 'dark']) {
      await phone.send('Emulation.setDeviceMetricsOverride', {width, height: 844, deviceScaleFactor: 1, mobile: true});
      await phone.send('Emulation.setEmulatedMedia', {features: [{name: 'prefers-color-scheme', value: scheme}]});
      for (const touch of [false, true]) {
        await phone.send('Emulation.setTouchEmulationEnabled', {enabled: touch});
        const minimum = touch ? 44 : 24;
        for (const path of ['/login', '/board', '/items', todos, '/items?q=account&sort=best', '/workflows', '/workflows/new-user-account', '/sync', item + '/edit', item]) {
          await phone.go(path);
          if (capture.has(path) && ((width === 390 && touch) || (width === 1280 && !touch))) {
            const {data} = await phone.send('Page.captureScreenshot');
            await writeFile(`${output}/${capture.get(path)}-${width}-${scheme}.png`, Buffer.from(data, 'base64'));
          }
          if (path === '/items') {
            // v1.3 (D40): from 1280 px the labels sit in their own column of the row; below, under the title.
            const row = await phone.js(`(() => {
              const row = document.querySelector('[data-items] [data-item="${item.split('/').pop()}"]');
              const t = row.querySelector('a[href="${item}"]').getBoundingClientRect(), m = row.querySelector('a[href^="/labels/"]').getBoundingClientRect();
              return {sameLine: m.top < t.bottom && m.bottom > t.top && m.left >= t.right, below: m.top >= t.bottom - 1};
            })()`);
            assert.ok(width >= 1280 ? row.sameLine : row.below, `items row at ${width}px: ${JSON.stringify(row)}`);
            if (touch && width < 768) {
              // v1.2 held a row to two lines here. v1.3 puts the labels under the title below 1280 px (§10.2
              // Items) and leaves the phone's look to the owner (PLAN.md M10): what holds is that the parts of
              // a row do not overlap, checked by \`below\` above for every width.
              await phone.js(`document.querySelectorAll('[data-tree-node]').forEach(el => el.open = true)`);
              const offCentre = await phone.js(`(() => {
                const centre = rect => rect.top + rect.height / 2;
                return [...document.querySelectorAll('[data-items] [data-item]')].filter(row => {
                  if ([...row.lastElementChild.children].some(el => el.checkVisibility())) return false;
                  const text = document.createRange();
                  text.selectNodeContents(row.querySelector('a[href^="/items/"] span'));
                  const box = (row.closest('summary') || row).getBoundingClientRect();
                  return Math.abs(centre(text.getBoundingClientRect()) - centre(box)) > 2;
                }).map(row => row.textContent);
              })()`);
              assert.deepEqual(offCentre, [], `tree title alignment at ${width}px: ${offCentre}`);
            }
          }
          if (path === item && width <= 390) {
            assert.ok(await phone.js(`(() => {
              const path = document.querySelector('nav[aria-label=Breadcrumb]');
              const title = path.nextElementSibling, bar = title.nextElementSibling;
              const kind = bar.firstElementChild.getBoundingClientRect(), edit = bar.lastElementChild.getBoundingClientRect();
              return title.matches('h1') && getComputedStyle(path).display === 'block' &&
                Math.abs(kind.y+kind.height/2-edit.y-edit.height/2) < 1;
            })()`));
            if (touch) {
              const indent = await phone.js(`(() => {
                const tree = document.querySelector('nav[aria-label=Breadcrumb] a');
                const text = document.createRange();
                text.selectNodeContents(tree);
                return text.getBoundingClientRect().left - document.querySelector('main h1').getBoundingClientRect().left;
              })()`);
              // v1.3 leaves the phone's look to the owner (§10.3 "Looking at it", PLAN.md M10): a note, not a failure.
              if (Math.abs(indent) > 1) phoneNotes.add(`NOTE phone look: breadcrumb text at ${width}px indented by ${indent}px`);
            }
          }
          if (path === todos) assert.equal(await phone.js(`getComputedStyle(document.querySelector('[data-advance-form] button')).whiteSpace`), 'nowrap');
          if (path === '/board') {
            // store-basic has no board columns: its todos sit in the one Unsorted column, and the
            // finished ones in that column's closed half.
            const columns = await phone.js(`[...document.querySelectorAll('[data-live=board] [data-column]')].map(body => {
              const el = body.closest('details'), {x,y,right,bottom} = el.getBoundingClientRect();
              return {x,y,right,bottom,open:el.open,title:el.querySelector('summary').textContent,
                closed:[...el.querySelectorAll('[data-closed] > summary')].map(s => s.textContent)};
            })`);
            assert.equal(columns.length, 1);
            assert.ok(columns[0].title.includes('Unsorted'));
            assert.equal(columns[0].open, true);
            assert.deepEqual(columns[0].closed, ['Closed (2)']);
          }
          await phone.js(`document.querySelectorAll('details').forEach(el => el.open = true)`);
          const m = await phone.js(measure);
          if (!(m.width === width && m.overflow === 0 && m.coarse === touch && !m.undersized.length &&
            m.tabs && (!touch || m.fonts) && m.checkboxes)) {
            const failure = `${path} ${width}px target ${minimum}: ${JSON.stringify(m)}`;
            if (!failures.has(failure)) console.error(failure);
            failures.add(failure);
          }
        }
      }
      assert.equal(await phone.js(`!!document.querySelector('[data-tree-node]')`), false);
      const status = scheme === 'light' ? 'blocked' : 'in_progress';
      await phone.js(`${select}.value='${status}'; ${select}.form.querySelector('button').click()`);
      await phone.until(`${select}?.selectedOptions[0].defaultSelected && ${select}.value === '${status}'`);
      console.log(`${width}/${scheme}: measured pages and verified native POST ${status}`);
    }
  }

  const list = await tab();
  const edit = await tab();
  await phone.go('/items/new?kind=todo');
  assert.ok(await phone.js(`document.querySelector('button[value=configure]').checkVisibility()`));
  const nativeTitle = 'Native actions on a todo with a title long enough to wrap across several lines of the desktop list';
  await phone.js(`document.querySelector('[name=title]').value=${JSON.stringify(nativeTitle)}; document.querySelector('[data-draft] button').click()`);
  await phone.until(`document.querySelector('main h1')?.textContent === ${JSON.stringify(nativeTitle)}`);
  const nativePath = await phone.js('location.pathname');
  await phone.js(`const childForm = document.querySelector('form[method=post][action="/items"]'); childForm.closest('details').open=true;
    childForm.elements.title.value='Native child'; childForm.querySelector('button').click()`);
  await phone.until(`[...document.querySelectorAll('main a')].some(el => el.textContent === 'Native child')`);
  await phone.js(`const add = document.querySelector('[data-stages] button[value=add]'); add.form.elements.text.value='Final check'; add.click()`);
  await phone.until(`document.querySelector('[role=checkbox][aria-label="Final check"]')`);
  await phone.js(`document.querySelector('[role=checkbox][aria-label="Final check"]').click()`);
  await phone.until(`document.querySelector('[role=checkbox][aria-label="Final check"][aria-checked=true]')`);
  const nativeButton = `document.querySelector('form[action="${nativePath}/advance"] button')`;
  // v1.1 also advanced from the board; its cards of v1.2 move through "Move to" (checked in the M9 group).
  for (const path of [todos]) {
    if (path === '/board') {
      await phone.go(nativePath);
      await phone.js(`document.querySelector('[role=checkbox]').click()`);
      await phone.until(`document.querySelector('[role=checkbox][aria-checked=false]')`);
    }
    await phone.go(path);
    if (path === todos) {
      assert.equal(await phone.js('innerWidth'), 1280);
      // v1.3 (D40): the row is a grid (reference with glyph, badge and title; then progress, due,
      // labels, parent, "Next stage"); the badge, the columns after the reference and the button line up.
      const rows = await phone.js(`[...document.querySelectorAll('[data-live=items] [data-item]')].map(row => {
        const title = row.querySelector('h2 a'), ref = row.querySelector('h2').parentElement;
        const text = document.createRange();
        text.selectNodeContents(title);
        return {path:title.pathname, lines:text.getClientRects().length, badge:ref.children[1].getBoundingClientRect().left,
          meta:ref.nextElementSibling.getBoundingClientRect().left, action:row.querySelector('[data-advance-form] button')?.getBoundingClientRect().right ?? null};
      })`);
      assert.ok(rows.length > 1 && rows.find(row => row.path === nativePath)?.lines > 1);
      for (const edge of ['badge', 'meta', 'action']) {
        const positions = rows.map(row => row[edge]).filter(x => x !== null);
        if (Math.max(...positions) - Math.min(...positions) > 1) failures.add(`1280px todo ${edge} edges: ${positions.join(', ')}`);
      }
    }
    const before = await phone.js('performance.timeOrigin');
    await phone.js(`${nativeButton}.click()`);
    await phone.until(`performance.timeOrigin !== ${before} && document.readyState === 'complete' && location.pathname+location.search === '${path}' && !${nativeButton}`);
    await phone.go(nativePath);
    assert.equal(await phone.js(`document.querySelector('[data-stages] progress').value`), 2);
  }
  const reader = '01M9FFQXW3BXVFA0N05TY65W3N';
  // Cards of v1.2 move by their "Move to" form; the one-tap advance lives on the todo list. A
  // phone that advances the reader there changes the board that two other tabs show.
  const card_ = `document.querySelector('[data-card="${reader}"]')`;
  const badge = `${card_}?.querySelector('progress')?.value`;
  for (const page of [list,edit]) {
    await page.go('/board');
    await page.until(`document.querySelector('[data-move-message]') && ${badge} === 0`);
  }
  const boardOrigins = await Promise.all([list,edit].map(page => page.js('performance.timeOrigin')));
  const watcher = await tab();
  await watcher.go('/board');
  await watcher.until(`${badge} === 0`);
  boardOrigins.push(await watcher.js('performance.timeOrigin'));
  await list.send('Page.bringToFront');
  await list.send('Emulation.setDeviceMetricsOverride', {width:390,height:844,deviceScaleFactor:1,mobile:true});
  await list.send('Emulation.setTouchEmulationEnabled', {enabled:true});
  await list.go(todos);
  const point = await list.js(`(() => {
    const button = document.querySelector('[data-item="${reader}"] [data-advance-form] button');
    button.scrollIntoView({block:'center'});
    const r = button.getBoundingClientRect();
    return {x:r.x + r.width/2, y:r.y + r.height/2};
  })()`);
  await list.send('Input.dispatchTouchEvent', {type:'touchStart',touchPoints:[point]});
  await list.send('Input.dispatchTouchEvent', {type:'touchEnd',touchPoints:[]});
  for (const [i,page] of [edit,watcher].entries()) {
    await page.until(`${badge} === 1`);
    assert.equal(await page.js('performance.timeOrigin'), boardOrigins[i + 1]);
  }
  await call('Target.closeTarget', {targetId:watcher.targetId});
  await list.go('/items?kind=todo&state=active&sort=due');
  const card = `document.querySelector('[data-item="${item.split('/').pop()}"]')`;
  await list.until(card);
  await edit.go(item + '/edit');
  const observed = await edit.js(hash);
  await edit.js(`const title=document.querySelector('[name=title]'); title.value='Browser draft'; title.dispatchEvent(new Event('input',{bubbles:true}))`);
  await phone.send('Emulation.setScriptExecutionDisabled', {value: false});
  await phone.go('/items/new?kind=note');
  await phone.until(`document.querySelector('button[value=configure]')?.hidden`);
  // v1.3: Kind is a pair of radio buttons (§10.2 editor pages).
  await phone.js(`const f=document.querySelector('[data-draft]'); f.elements.title.value='Keep title'; f.elements.body.value='Keep body'; const todo=f.querySelector('input[name=kind][value=todo]'); todo.checked=true; todo.dispatchEvent(new Event('change',{bubbles:true}))`);
  await phone.until(`document.querySelector('[name=workflow]') && document.querySelector('button[value=configure]')?.hidden`);
  assert.ok(await phone.js(`document.querySelector('[name=title]').value==='Keep title' && document.querySelector('[name=body]').value==='Keep body'`));
  for (const width of [320, 390]) {
    await phone.send('Emulation.setDeviceMetricsOverride', {width, height: 844, deviceScaleFactor: 1, mobile: true});
    await phone.send('Emulation.setTouchEmulationEnabled', {enabled: true});
    assert.ok(await phone.js(`(() => {
      const preview = document.querySelector('button[value=preview]');
      return preview.getBoundingClientRect().top === preview.nextElementSibling.getBoundingClientRect().top &&
        document.documentElement.scrollWidth === innerWidth;
    })()`), `new form buttons at ${width}px`);
  }
  await phone.send('Emulation.setDeviceMetricsOverride', {width: 390, height: 844, deviceScaleFactor: 1, mobile: true});
  await phone.go(item);
  const timeOrigin = await phone.js('performance.timeOrigin');
  await phone.js(`document.querySelector('form[action="${action}"] button[name=status]').click()`);
  await phone.until(`${select}?.value === 'done'`);
  await phone.until(`document.querySelector('[data-subtree-progress] progress').value === 2`);
  await list.until(`${card} === null || ${liveMissed}`);
  if (await list.js(`${card} !== null`)) {
    knownLegacy.add(`B142-2 (Items does not refresh live): the active todos kept a todo that left them and said ${j(await list.js(`document.querySelector('[data-message]').textContent`))}`);
    await list.go('/items?kind=todo&state=active&sort=due');
    assert.equal(await list.js(card), null);
  }
  assert.equal(await phone.js('performance.timeOrigin'), timeOrigin);
  assert.ok(await phone.js(`Array.from(document.querySelectorAll('[data-item] input[name=hash]')).every(el => el.value === ${select}.form.elements.hash.value && el.value !== '${observed}')`));
  assert.equal(await phone.js(`document.querySelector('[data-stages] progress').value`), 2);
  // The tree roll-up is now on the Tree page rather than in an item sidebar.
  const tree = await tab();
  await tree.go('/items');
  assert.equal(await tree.js(`document.querySelector('[data-tree-node] progress').value`), 9);
  await edit.until(`document.querySelector('[role=status]')?.textContent.includes('changed elsewhere')`);
  assert.equal(await edit.js(hash), observed);
  assert.equal(await edit.js('title.value'), 'Browser draft');
  await edit.js(`document.querySelector('form[data-draft] button[type=submit]').click()`);
  await edit.until(`performance.getEntriesByType('navigation')[0].responseStatus === 409`);
  assert.equal(await edit.js(`document.querySelector('form[data-draft] [name=title]').value`), 'Browser draft');
  console.log('Done POST updated both tabs; third tab retained draft and original hash, then retained draft on 409');

  // Hold a real refresh after its GET while the reader opens a confirmation and edits a note.
  await phone.js(`const get = window.fetch; window.fetch = async (...args) => {
    const result = await get(...args);
    if (!args[1]?.method) await new Promise(resolve => window.releaseRefresh = resolve);
    return result;
  }`);
  await list.go(item);
  await list.js(`${select}.value = 'blocked'; ${select}.form.requestSubmit()`);
  await phone.until(`typeof window.releaseRefresh === 'function'`);
  // v1.3: the delete confirmation sits in the actions' "More actions" pop-over, which holds data-protect-open.
  await phone.js(`const more = document.querySelector('[data-item-actions] [data-pop]'); more.open = true;
    const confirm = [...more.querySelectorAll('details')].find(d => d.querySelector('summary').textContent.includes('Delete')); confirm.open = true;
    const stageEdit = document.querySelector('[data-stage-controls]'); stageEdit.closest('[data-stage-row]').open = true; stageEdit.open = true;
    const note = stageEdit.querySelector('form input[name=text]');
    note.value = 'Inline draft'; note.dispatchEvent(new Event('input', {bubbles:true}));
    window.fetch = get; window.releaseRefresh()`);
  await phone.until(`document.querySelector('[role=status]').textContent.includes('changed elsewhere')`);
  assert.ok(await phone.js(`note.isConnected && note.value === 'Inline draft' && more.open && confirm.open && confirm.isConnected && confirm.querySelector('[name=hash]').value === note.form.elements.hash.value && ${select}.value === 'done'`));
  console.log('Intervening inline edit and open delete confirmation survived an in-flight refresh');

  await phone.js(`let stagePosts = 0;
    window.fetch = async (...args) => {
      const result = await get(...args);
      if (args[1]?.method === 'POST') { ++stagePosts; await new Promise(resolve => window.finishConflict = resolve); }
      return result;
    };
    const staleSelect = ${select}, staleHash = staleSelect.form.elements.hash.value;
    staleSelect.value = 'skipped'; staleSelect.form.querySelector('button').click()`);
  await phone.until(`typeof window.finishConflict === 'function'`);
  await phone.js(`note.value = 'Edited during POST'; note.dispatchEvent(new Event('input', {bubbles:true})); window.finishConflict()`);
  await phone.until(`document.querySelector('[data-comparison]')`);
  assert.ok(await phone.js(`(() => {
    const comparison = document.querySelector('[data-comparison]');
    const retry = comparison.querySelector('form');
    return stagePosts === 1 && staleSelect.isConnected && staleSelect.value === 'skipped' &&
      staleSelect.form.elements.hash.value === staleHash && !comparison.textContent.includes(staleHash) &&
      comparison.textContent.includes('You set "Provision Slurm account" to ⊖ Skipped') &&
      retry.elements.status.type === 'hidden' &&
      retry.elements.status.value === 'skipped' && retry.elements.hash.value !== staleHash &&
      comparison.textContent.includes('Provision Slurm account ⊘ Blocked') &&
      note.isConnected && note.value === 'Edited during POST' && note.form.elements.hash.value === staleHash;
  })()`));
  await phone.send('Emulation.setDeviceMetricsOverride', {width:320,height:844,deviceScaleFactor:1,mobile:true});
  const comparisonSize = await phone.js(measure);
  assert.equal(comparisonSize.width, 320);
  assert.equal(comparisonSize.overflow, 0);
  await phone.send('Emulation.setDeviceMetricsOverride', {width:390,height:844,deviceScaleFactor:1,mobile:true});
  console.log('First stale click showed both versions from one POST and retained the other open draft');

  await phone.go('/items/new?kind=todo');
  await phone.js(`document.querySelector('[name=title]').value = 'Phone checklist';
    document.querySelector('form[data-draft] button[type=submit]').click()`);
  await phone.until(`document.querySelector('main h1')?.textContent === 'Phone checklist' &&
    document.readyState === 'complete' && document.querySelector('[data-message]')`);
  const count = `Number(document.querySelector('[data-activity-count]').textContent.split('·')[1])`;
  // v1.3: the values are side rows (label, value, edit); "Updated" holds the time of the last change.
  const last = `[...document.querySelectorAll('[data-item-values] > div')].find(row => row.firstElementChild?.textContent === 'Updated').querySelector('time').dateTime`;
  const ticked = async (previous, state) => {
    await phone.until(`document.querySelector('[data-item-heading]').innerText.includes('${state}') &&
      ${count} > ${previous.count} && ${last} !== ${JSON.stringify(previous.last)}`);
  };
  async function snapshot() {
    const previous = await phone.js(`({count:${count},last:${last}})`);
    // Stored timestamps have one-second precision. Cross that boundary before posting.
    await delay(Math.max(0, Date.parse(previous.last) + 1001 - Date.now()));
    return previous;
  }
  const initial = await snapshot();
  await phone.js(`const stageName = document.querySelector('[data-stages] > form [name=text]');
    const original = stageName.form.elements.hash.value;
    stageName.value = 'Retain this stage draft'; stageName.dispatchEvent(new Event('input',{bubbles:true}));
    document.querySelector('[data-stage-row] button[name=status]').click()`);
  await phone.until(`document.querySelector('[data-stage-row] select')?.value === 'done' &&
    document.querySelector('[data-stage-row] button[role=checkbox][aria-checked=true]')?.value === 'not_started' &&
    document.querySelector('[data-subtree-progress]').textContent.trim().replace(/\\s+/g, ' ') === 'This subtree: 1/1'`);
  const local = await phone.js(`({draft: stageName.value, connected: stageName.isConnected,
    originalHash: stageName.form.elements.hash.value === original,
    summary: document.querySelector('[data-stages] > p').textContent.trim().replace(/\\s+/g, ' '),
    savedHash: document.querySelector('[data-stage-row] select').form.elements.hash.value !== original})`);
  assert.deepEqual(local, {draft: 'Retain this stage draft', connected: true, originalHash: true,
    summary: 'This todo: 1/1', savedHash: true});
  // The v1 summary showed both the derived state and progress; state is now in the header.
  const header = await phone.js(`document.querySelector('[data-item] header').innerText`);
  if (!header.includes('● Done')) failures.add(`390px Phone checklist header after tick: expected ● Done alongside This todo: 1/1; got ${JSON.stringify(header)}`);
  const simple = await phone.js('location.pathname');
  await ticked(initial, '● Done');
  await list.go(simple);
  const external = await snapshot();
  await list.js(`document.querySelector('[role=checkbox]').click()`);
  await ticked(external, '○ Not started');
  assert.ok(await phone.js(`stageName.isConnected && stageName.form.elements.hash.value === original && stageName.value === 'Retain this stage draft'`));
  await phone.go(simple);
  const open = await snapshot();
  await phone.js(`const options = document.querySelector('[data-stage-row] details'); options.open = true;
    document.querySelector('[role=checkbox]').click()`);
  await ticked(open, '● Done');
  assert.ok(await phone.js('options.isConnected && options.open'));
  await phone.go(simple);
  const closedOptions = await snapshot();
  await phone.js(`document.querySelector('[role=checkbox]').click()`);
  await phone.until(`document.querySelector('[role=checkbox]').getAttribute('aria-checked') === 'false'`);
  await ticked(closedOptions, '○ Not started');
  await phone.go(todos);
  await phone.js(`const filter = document.querySelector('[name=q]'); filter.value = 'Pending filter';
    filter.dispatchEvent(new Event('input', {bubbles:true}));
    document.querySelector('form[action="${simple}/advance"] button').click()`);
  await phone.until(`!document.querySelector('[data-item="${simple.split('/').pop()}"]')`);
  assert.equal(await phone.js(`document.querySelector('[name=q]').value`), 'Pending filter');

  await list.go(todos);
  await list.js(`const send = window.fetch; let posts = 0;
    window.fetch = async (...args) => {
      if (args[1]?.method !== 'POST') return send(...args);
      ++posts;
      const result = await send(...args);
      if (posts === 1) await new Promise(resolve => window.finishPost = resolve);
      return result;
    };
    const [first, second] = document.querySelectorAll('[data-advance-form] button');
    const firstHash = first.form.elements.hash.value, secondHash = second.form.elements.hash.value;
    const firstAction = first.form.getAttribute('action'), secondAction = second.form.getAttribute('action');
    first.click(); second.click()`);
  await list.until(`typeof window.finishPost === 'function'`);
  assert.ok(await list.js(`posts === 1 && second.disabled && document.querySelector('[role=status]').textContent === 'saving stage…'`));
  await list.js('window.finishPost()');
  await list.until(`document.querySelector('form[action="' + firstAction + '"]')?.elements.hash.value !== firstHash`);
  await list.js(`document.querySelector('form[action="' + secondAction + '"] button').click()`);
  await list.until(`posts === 2 && document.querySelector('form[action="' + secondAction + '"]')?.elements.hash.value !== secondHash`);
  for (const page of [phone, edit, tree]) await call('Target.closeTarget', {targetId:page.targetId});
  await list.send('Page.navigate', {url:'about:blank'});
  const tabs = [];
  for (let i = 0; i < 8; ++i) {
    const page = await tab(false);
    await page.send('Page.enable');
    await page.send('Page.addScriptToEvaluateOnNewDocument', {source: `
      window.EventSource = class extends EventSource {
        constructor(...args) { super(...args); window.boardEvents = this; }
      };`});
    await page.send('Page.bringToFront');
    if (i) await tabs[i-1].until('document.hidden && boardEvents.readyState === EventSource.CLOSED');
    await page.go('/board');
    await page.until(`window.boardEvents?.readyState === EventSource.OPEN`);
    tabs.push(page);
  }
  assert.equal(await tabs[0].js('document.hidden'), true);
  const lastTab = tabs.at(-1);
  // The board's cards have no one-tap advance in v1.2: the list does it, and the board follows.
  await list.go(todos);
  const formAction = await list.js(`[...document.querySelectorAll('[data-live=items] [data-item]')]
    .find(row => row.querySelector('progress') && row.querySelector('progress').value + 1 < row.querySelector('progress').max)
    .querySelector('[data-advance-form]').getAttribute('action')`);
  const id = formAction.split('/')[2];
  const version = `document.querySelector('[data-card="${id}"]')?.dataset.hash`;
  const progress = `document.querySelector('[data-card="${id}"] progress').value`;
  const beforeAdvance = await tabs[0].js(progress);
  const old = await tabs[0].js(version);
  await list.js(`document.querySelector('form[action="${formAction}"] button').click()`);
  await lastTab.until(`${version} !== ${JSON.stringify(old)} && ${progress} === ${beforeAdvance + 1}`);
  assert.equal(await tabs[0].js(progress), beforeAdvance);
  await tabs[0].send('Page.bringToFront');
  await tabs[0].until(`${version} !== ${JSON.stringify(old)} && ${progress} === ${beforeAdvance + 1}`);
  const resumed = await tabs[0].send('Page.captureScreenshot');
  await writeFile(`${output}/board-resumed.png`, Buffer.from(resumed.data, 'base64'));
  console.log('Eight board tabs loaded and the returning tab caught up');
  console.log('A delayed first POST disabled the second todo action with feedback; its next enabled click saved');
} finally {
  chrome.kill();
  await closed;
  await rm(profile, {recursive:true, force:true, maxRetries:8, retryDelay:100});
  for (const note of phoneNotes) console.log(note);
  for (const known of knownLegacy) console.log(`KNOWN-RED ${known}`);
}
assert.equal(failures.size, 0, [...failures].join('\n'));

}

async function m9(config) {
const {mode, servers, output, profile} = config;
const only = config.only ? new RegExp(config.only) : null;
await mkdir(output, {recursive: true});
const repeatText = process.env.BROWSER_REPEAT ?? '';
if (repeatText !== '' && !(/^[1-9][0-9]{0,2}$/.test(repeatText) && Number(repeatText) <= 100)) {
  console.log(`FAILED: BROWSER_REPEAT ${JSON.stringify(repeatText)} is not a whole number from 1 to 100`);
  process.exit(1);
}
const REPEAT = repeatText === '' ? 1 : Number(repeatText);
if (REPEAT > 1) console.log(`NOTE BROWSER_REPEAT=${REPEAT}: every selected check runs ${REPEAT} times, named "name #i"`);

const chrome = spawn(process.env.CHROME_BIN || '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome', [
  '--headless', '--remote-debugging-pipe', `--user-data-dir=${profile}`, '--disable-background-networking',
  '--no-first-run', '--disable-features=BackForwardCache', '--disable-component-update', '--disable-sync', '--no-proxy-server',
  '--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1, EXCLUDE localhost, EXCLUDE *.localhost', 'about:blank',
], {stdio: ['ignore', 'ignore', 'ignore', 'pipe', 'pipe']});
const chromeClosed = new Promise(resolve => chrome.once('close', resolve));
const pending = new Map(), listeners = new Map();
let serial = 0, remainder = '';
function disconnected(error) {
  for (const settle of pending.values()) settle({error: {message: error.message}});
}
chrome.on('error', disconnected);
chrome.stdio[3].on('error', disconnected);
chrome.on('exit', () => disconnected(Error('Chrome exited')));
chrome.stdio[4].setEncoding('utf8').on('data', chunk => {
  const parts = (remainder + chunk).split('\0');
  remainder = parts.pop();
  for (const raw of parts) {
    const m = JSON.parse(raw);
    if (m.id) pending.get(m.id)?.(m);
    else listeners.get(m.sessionId)?.(m.method, m.params);
  }
});
function cdp(method, params = {}, sessionId) {
  const id = ++serial;
  return new Promise((resolve, reject) => {
    const timer = setTimeout(() => { pending.delete(id); reject(Error(`CDP timeout: ${method}`)); }, 20000);
    pending.set(id, r => { clearTimeout(timer); pending.delete(id); r.error ? reject(Error(`${method}: ${r.error.message}`)) : resolve(r.result); });
    chrome.stdio[3].write(JSON.stringify({id, method, params, sessionId}) + '\0');
  });
}
// The browser's name and version, printed once: some cells assert what this browser does (the dead-key event sequence).
const browserProduct = (await cdp('Browser.getVersion')).product;
console.log(`NOTE browser: ${browserProduct}`);
const j = JSON.stringify;
const watchdog = setTimeout(() => { console.error('watchdog: the browser checks ran for 40 minutes'); chrome.kill(); process.exit(2); }, 40 * 60 * 1000);

async function eventually(fn, what, deadline = 10000) {
  const stop = Date.now() + deadline;
  let last;
  do {
    try { const o = await fn(); if (o) return o; } catch (e) { last = e; if (!/context|detached|Target closed|navigat/i.test(String(e))) throw e; }
    await delay(30);
  } while (Date.now() < stop);
  throw Error(`timeout: ${what}${last ? ` (${String(last).slice(0, 120)})` : ''}`);
}

// ---------------------------------------------------------------- expressions for the page
const q = sel => `document.querySelector(${j(sel)})`;
const qa = sel => `[...document.querySelectorAll(${j(sel)})]`;
const withText = (sel, text, exact = true) =>
  `${qa(sel)}.find(e => ${exact ? `e.textContent.trim() === ${j(text)}` : `e.textContent.includes(${j(text)})`})`;
const summaryOf = text => `${qa('summary')}.find(e => e.textContent.trim().startsWith(${j(text)}))`;

// ---------------------------------------------------------------- tabs and real input
const KEYS = {
  Escape: [27, 'Escape'], Enter: [13, 'Enter'], Tab: [9, 'Tab'], Backspace: [8, 'Backspace'], Delete: [46, 'Delete'],
  ArrowLeft: [37, 'ArrowLeft'], ArrowUp: [38, 'ArrowUp'], ArrowRight: [39, 'ArrowRight'], ArrowDown: [40, 'ArrowDown'],
  Home: [36, 'Home'], End: [35, 'End'], PageDown: [34, 'PageDown'], PageUp: [33, 'PageUp'], ' ': [32, 'Space'],
};
const PUNCT = {'.': [190, 'Period'], ',': [188, 'Comma'], ':': [186, 'Semicolon', 8], ';': [186, 'Semicolon'], '-': [189, 'Minus'],
  '!': [49, 'Digit1', 8], '/': [191, 'Slash'], '#': [51, 'Digit3', 8], '*': [56, 'Digit8', 8], '"': [222, 'Quote', 8], "'": [222, 'Quote'],
  '=': [187, 'Equal'], '[': [219, 'BracketLeft'], ']': [221, 'BracketRight'], '`': [192, 'Backquote'], '(': [57, 'Digit9', 8], ')': [48, 'Digit0', 8],
  '{': [219, 'BracketLeft', 8], '}': [221, 'BracketRight', 8], '_': [189, 'Minus', 8], '+': [187, 'Equal', 8], '<': [188, 'Comma', 8], '>': [190, 'Period', 8],
  '?': [191, 'Slash', 8], '\\': [220, 'Backslash'], '|': [220, 'Backslash', 8], '$': [52, 'Digit4', 8], '%': [53, 'Digit5', 8], '&': [55, 'Digit7', 8], '@': [50, 'Digit2', 8], '~': [192, 'Backquote', 8], '^': [54, 'Digit6', 8]};
const COMMAND = process.platform === 'darwin' ? 4 : 2;
const allTabs = new Set();
const sessions = [];

async function openTab({origin, width = 1280, height = 844, scheme = 'light', touch = false, script = true, label = '', newWindow = true} = {}) {
  const {targetId} = await cdp('Target.createTarget', {url: 'about:blank', newWindow});
  const {sessionId} = await cdp('Target.attachToTarget', {targetId, flatten: true});
  const send = (method, params) => cdp(method, params, sessionId);
  const requests = [], paused = [], violations = [], problems = [], handlers = new Map();
  let dragData;
  listeners.set(sessionId, (method, p) => {
    if (method === 'Network.requestWillBeSent') {
      const u = new URL(p.request.url);
      const before = requests.findLast(r => r.id === p.requestId);
      if (before && p.redirectResponse) before.status = p.redirectResponse.status;
      requests.push({method: p.request.method, path: u.pathname + u.search, url: p.request.url, body: p.request.postData, id: p.requestId, type: p.type, at: Date.now()});
    }
    if (method === 'Network.responseReceived') { const r = requests.findLast(x => x.id === p.requestId); if (r) r.status = p.response.status; }
    if (method === 'Fetch.requestPaused') paused.push(p);
    if (method === 'Input.dragIntercepted') dragData = p.data;
    if (method === 'Runtime.exceptionThrown') problems.push({kind: 'exception', text: p.exceptionDetails?.exception?.description || p.exceptionDetails?.text});
    if (method === 'Log.entryAdded' && /Content Security Policy|Refused to (apply|execute|load|connect|create)/.test(p.entry.text)) {
      violations.push({text: p.entry.text.slice(0, 240), url: p.entry.url});
    }
    if (method === 'Page.javascriptDialogOpening') send('Page.handleJavaScriptDialog', {accept: true}).catch(() => {});
    for (const fn of handlers.get(method) ?? []) fn(p);
  });
  await Promise.all(['Page.enable', 'Network.enable', 'Runtime.enable', 'Log.enable'].map(m => send(m)));
  if (newWindow) await send('Emulation.setFocusEmulationEnabled', {enabled: true});
  // Observation only: a listener that records the violations the page's own policy reports.
  await send('Page.addScriptToEvaluateOnNewDocument', {source: `
    window.__csp = [];
    document.addEventListener('securitypolicyviolation', e => {
      const el = e.composedPath?.()[0] ?? e.target;
      __csp.push({directive: e.violatedDirective, sample: e.sample, tag: el?.tagName, line: e.lineNumber});
    }, true);`});
  await send('Emulation.setDeviceMetricsOverride', {width, height, deviceScaleFactor: 1, mobile: touch});
  await send('Emulation.setTouchEmulationEnabled', {enabled: touch, maxTouchPoints: touch ? 5 : 1});
  await send('Emulation.setEmulatedMedia', {features: [{name: 'prefers-color-scheme', value: scheme}]});
  if (!script) await send('Emulation.setScriptExecutionDisabled', {value: true});

  const t = {origin, width, height, scheme, touch, send, requests, paused, violations, problems, targetId, label};
  t.on = (method, fn) => { handlers.set(method, [...(handlers.get(method) ?? []), fn]); };
  t.js = async expression => {
    const {result, exceptionDetails} = await send('Runtime.evaluate', {expression, returnByValue: true, awaitPromise: true});
    if (exceptionDetails) throw Error(exceptionDetails.exception?.description || exceptionDetails.text);
    return result.value;
  };
  t.until = (expression, what, ms) => eventually(() => t.js(expression), what ?? expression, ms);
  t.noScript = !script;
  t.send = send;
  t.frames = () => t.noScript ? Promise.resolve() : t.js('new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r)))');
  t.status = () => t.js(`performance.getEntriesByType('navigation')[0]?.responseStatus`);
  t.page = () => t.js('location.pathname + location.search');
  t.enableScript = async on => send('Emulation.setScriptExecutionDisabled', {value: !on});
  t.viewport = async (w, h = height) => {
    t.width = w; t.height = h;
    await send('Emulation.setDeviceMetricsOverride', {width: w, height: h, deviceScaleFactor: 1, mobile: t.touch});
  };
  t.emulate = async (o = {}) => {
    if (o.scheme) { t.scheme = o.scheme; await send('Emulation.setEmulatedMedia', {features: [{name: 'prefers-color-scheme', value: o.scheme}]}); }
    if (o.touch !== undefined) {
      t.touch = o.touch;
      await send('Emulation.setTouchEmulationEnabled', {enabled: o.touch, maxTouchPoints: o.touch ? 5 : 1});
    }
    await send('Emulation.setDeviceMetricsOverride', {width: o.width ?? t.width, height: o.height ?? t.height, deviceScaleFactor: 1, mobile: t.touch});
    if (o.width) t.width = o.width;
  };
  // Diagnosis for a status that is not the expected one, empty when it is: the last navigation with its redirects
  // (method, URL, status), the start of the body of the last answer and of the text the page shows, and the posted
  // form fields (name and the JSON of the value, at most 500 characters each). It changes no assertion.
  t.diagnose = async want => {
    try {
      if (await t.status() === want) return '';
      const last = requests.findLast(r => r.type === 'Document');
      const docs = last ? requests.filter(r => r.id === last.id) : [];
      const flat = s => String(s).replace(/\s+/g, ' ').trim().slice(0, 300);
      const body = last ? await send('Network.getResponseBody', {requestId: last.id}).then(r => flat(r.base64Encoded ? '(binary)' : r.body), e => `(unavailable: ${String(e).slice(0, 60)})`) : '(no document request)';
      const text = await t.js(`document.body ? document.body.innerText : ''`).then(flat, () => '(unreadable)');
      const post = docs.find(r => r.method !== 'GET');
      let fields = '';
      if (post) {
        const raw = post.body ?? await send('Network.getRequestPostData', {requestId: post.id}).then(r => r.postData, () => undefined);
        fields = raw === undefined ? ' fields: (not available)' : ` fields: ${[...new URLSearchParams(raw)].map(([k, v]) => `${k}=${j(v).slice(0, 500)}`).join(' ')}`;
      }
      return ` [expected status ${want}, seen ${await t.status()}; requests: ${docs.map(r => `${r.method} ${r.url} -> ${r.status ?? 'no answer'}`).join('; ')}; response body: ${j(body)}; page text: ${j(text)};${fields}]`;
    } catch (e) { return ` [no diagnosis: ${String(e).slice(0, 100)}]`; }
  };
  t.go = async (path, expectStatus = 200) => {
    const nav = await send('Page.navigate', {url: origin + path});
    assert.ok(!nav.errorText, `${origin}${path}: ${nav.errorText}`);
    // With expectStatus 0 the page is not waited for: an asset is held back on purpose.
    await t.until(expectStatus === 0 ? `location.pathname === ${j(path.split('?')[0])} && document.readyState !== 'loading'`
      : `document.readyState === 'complete' && location.href !== 'about:blank'`, `load of ${path}`);
    if (expectStatus) assert.equal(await t.status(), expectStatus, `status of ${path}${await t.diagnose(expectStatus)}`);
  };
  // The browser's own Back: one step in the tab's history.
  t.back = async () => {
    const {currentIndex, entries} = await send('Page.getNavigationHistory');
    assert.ok(currentIndex > 0, 'there is a page to go back to');
    await send('Page.navigateToHistoryEntry', {entryId: entries[currentIndex - 1].id});
  };
  // Navigates and keeps waiting while the browser is still on the old document.
  t.submitted = async (trigger, what = 'navigation', expectStatus) => {
    const old = await t.js('performance.timeOrigin');
    await trigger();
    await t.until(`performance.timeOrigin !== ${old} && document.readyState === 'complete'`, `${what}: a new document`);
    if (expectStatus) assert.equal(await t.status(), expectStatus, `${what}: status${await t.diagnose(expectStatus)}`);
  };
  t.csp = async () => {
    const reports = await t.js('window.__csp ?? []');
    return {logged: violations.slice(), reported: reports};
  };
  t.cspCount = () => violations.length;

  // ---- geometry
  t.rect = async expression => t.js(`(() => { const el = ${expression}; if (!el) return null; const r = el.getBoundingClientRect();
    return {x: r.x, y: r.y, w: r.width, h: r.height, right: r.right, bottom: r.bottom}; })()`);
  t.reveal = async expression => {
    // The reveal stands for the user scrolling the page's scroller; the window's own scroll is put back, as only a
    // page that makes the document taller than the window has one (B142-5, `layout.window-does-not-scroll`).
    const ok = await t.js(`(() => { const el = ${expression}; if (!el) return false;
      const doc = document.scrollingElement, top = doc.scrollTop, left = doc.scrollLeft;
      const r = el.getBoundingClientRect();
      if (r.top < 70 || r.bottom > innerHeight - 70) el.scrollIntoView({block: 'center', behavior: 'instant'});
      const h = el.getBoundingClientRect();
      if (h.left < 0 || h.right > innerWidth) el.scrollIntoView({block: 'nearest', inline: 'center', behavior: 'instant'});
      doc.scrollTo({top, left, behavior: 'instant'});
      return true; })()`);
    assert.ok(ok, `no element for ${expression.slice(0, 400)}`);
    await t.frames();
  };
  // `free`: the point is one inside the element that no link, button or field covers (a summary that holds a form).
  t.point = async (expression, free = false) => {
    const p = await t.js(`(() => { const el = ${expression};
      const r = el.getBoundingClientRect();
      const interactive = h => !!h?.closest?.('a, button, input, select, textarea, label');
      const at = (x, y) => { let hit = document.elementFromPoint(x, y); while (hit?.shadowRoot) { const inner = hit.shadowRoot.elementFromPoint(x, y); if (!inner || inner === hit) break; hit = inner; } return hit; };
      let x = r.x + Math.min(r.width / 2, 60), y = r.y + Math.min(r.height / 2, 14), hit = at(x, y);
      if (${free} && interactive(hit)) {
        search: for (const fy of [0.5, 0.25, 0.75, 0.1, 0.9]) for (let fx = r.width - 4; fx > 0; fx -= 6) {
          const h = at(r.x + fx, r.y + r.height * fy);
          if (h && !interactive(h) && (el === h || el.contains(h))) { x = r.x + fx; y = r.y + r.height * fy; hit = h; break search; }
        }
      }
      return {x, y, rect: [r.x, r.y, r.width, r.height].map(Math.round).join(','), ok: !!hit && (el === hit || el.contains(hit) || hit.contains(el) || el.getRootNode().host === hit),
        hit: hit && (hit.tagName + ' ' + (hit.getAttribute('aria-label') || hit.textContent.trim().slice(0, 30)))}; })()`);
    return p;
  };

  // ---- pointer and touch
  t.mouseTo = async (x, y) => send('Input.dispatchMouseEvent', {type: 'mouseMoved', x, y});
  t.click = async (expression, {reveal = true, double = false, left = false} = {}) => {
    // The target is brought into view and must be what the pointer hits; a layout that is still settling gets a bounded number of frames.
    let p;
    for (let attempt = 0; attempt < 8; ++attempt) {
      if (reveal) await t.reveal(expression);
      p = await t.point(expression, left);
      if (p.ok) break;
      await t.frames();
    }
    assert.ok(p.ok, `click on ${expression.slice(60, 260)}: covered by ${p.hit} (target at ${p.rect}, main ${await t.js(`(() => { const m = document.querySelector('main'); return [m.scrollTop, m.scrollHeight, m.clientHeight].join('/'); })()`)}, viewport ${t.width}x${t.height})`);
    await t.pointerAt(p.x, p.y, double ? 2 : 1);
  };
  t.pointerAt = async (x, y, count = 1) => {
    if (t.touch) {
      for (let i = 0; i < count; ++i) {
        await send('Input.dispatchTouchEvent', {type: 'touchStart', touchPoints: [{x, y}]});
        await send('Input.dispatchTouchEvent', {type: 'touchEnd', touchPoints: []});
      }
    } else {
      await send('Input.dispatchMouseEvent', {type: 'mouseMoved', x, y});
      for (let i = 1; i <= count; ++i) {
        await send('Input.dispatchMouseEvent', {type: 'mousePressed', x, y, button: 'left', clickCount: i});
        await send('Input.dispatchMouseEvent', {type: 'mouseReleased', x, y, button: 'left', clickCount: i});
      }
    }
  };
  // A real wheel (mouse) or touch scroll gesture; the page decides what moves.
  t.scroll = async (x, y, dy) => {
    if (t.touch) await send('Input.synthesizeScrollGesture', {x, y, yDistance: -dy, gestureSourceType: 'touch', speed: 4000});
    else await send('Input.dispatchMouseEvent', {type: 'mouseWheel', x, y, deltaX: 0, deltaY: dy});
    await t.frames();
  };
  // Drags with the mouse. Chromium reports the drag instead of starting a native one; it is then
  // dropped with the protocol's drag events, the way Puppeteer's `dragAndDrop` does it.
  t.drag = async (from, to, {hover = []} = {}) => {
    dragData = undefined;
    await send('Input.setInterceptDrags', {enabled: true});
    try {
      await send('Input.dispatchMouseEvent', {type: 'mouseMoved', x: from.x, y: from.y});
      await send('Input.dispatchMouseEvent', {type: 'mousePressed', x: from.x, y: from.y, button: 'left', buttons: 1, clickCount: 1});
      const steps = 8;
      for (let i = 1; i <= steps && !dragData; ++i) {
        const x = from.x + (to.x - from.x) * i / steps, y = from.y + (to.y - from.y) * i / steps;
        await send('Input.dispatchMouseEvent', {type: 'mouseMoved', x, y, button: 'left', buttons: 1});
        await delay(10);
      }
      await eventually(() => dragData, 'the browser starts a drag (dragIntercepted)', 3000);
      const data = dragData;
      for (const type of ['dragEnter', 'dragOver']) await send('Input.dispatchDragEvent', {type, x: to.x, y: to.y, data});
      for (const p of hover) await send('Input.dispatchDragEvent', {type: 'dragOver', x: p.x, y: p.y, data});
      await send('Input.dispatchDragEvent', {type: 'drop', x: to.x, y: to.y, data});
      await send('Input.dispatchMouseEvent', {type: 'mouseReleased', x: to.x, y: to.y, button: 'left', buttons: 0, clickCount: 1});
    } finally {
      await send('Input.setInterceptDrags', {enabled: false}).catch(() => {});
    }
  };

  // ---- keyboard
  const describe = ch => {
    if (/^[a-z]$/.test(ch)) return {code: `Key${ch.toUpperCase()}`, vk: ch.toUpperCase().charCodeAt(0), mods: 0};
    if (/^[A-Z]$/.test(ch)) return {code: `Key${ch}`, vk: ch.charCodeAt(0), mods: 8};
    if (/^[0-9]$/.test(ch)) return {code: `Digit${ch}`, vk: ch.charCodeAt(0), mods: 0};
    if (KEYS[ch]) return {code: KEYS[ch][1], vk: KEYS[ch][0], mods: 0};
    const [vk, code, mods = 0] = PUNCT[ch] ?? [0, '', 0];
    return {code, vk, mods};
  };
  t.key = async (name, {mods = 0, repeat = 1, commands} = {}) => {
    const [vk, code] = KEYS[name] ?? [0, name];
    for (let i = 0; i < repeat; ++i) {
      await send('Input.dispatchKeyEvent', {type: 'keyDown', key: name, code, windowsVirtualKeyCode: vk, modifiers: mods, ...(name === 'Enter' ? {text: '\r'} : {}), ...(commands ? {commands} : {})});
      await send('Input.dispatchKeyEvent', {type: 'keyUp', key: name, code, windowsVirtualKeyCode: vk, modifiers: mods});
    }
  };
  // One key event per character, so that a keydown handler (Vim, the page) sees each of them.
  t.type = async text => {
    for (const ch of text) {
      if (ch === '\n') { await t.key('Enter'); continue; }
      const {code, vk, mods} = describe(ch);
      await send('Input.dispatchKeyEvent', {type: 'keyDown', key: ch, code, windowsVirtualKeyCode: vk, modifiers: mods, text: ch, unmodifiedText: ch});
      await send('Input.dispatchKeyEvent', {type: 'keyUp', key: ch, code, windowsVirtualKeyCode: vk, modifiers: mods});
    }
  };
  t.insert = text => send('Input.insertText', {text});
  t.chord = async (letter, mods = COMMAND, commands) => {
    const code = `Key${letter.toUpperCase()}`, vk = letter.toUpperCase().charCodeAt(0);
    await send('Input.dispatchKeyEvent', {type: 'keyDown', key: letter, code, windowsVirtualKeyCode: vk, modifiers: mods, ...(commands ? {commands} : {})});
    await send('Input.dispatchKeyEvent', {type: 'keyUp', key: letter, code, windowsVirtualKeyCode: vk, modifiers: mods});
  };
  t.selectAll = () => t.chord('a', COMMAND, ['selectAll']);
  // Moves the focus with the Tab key until `expression` is the active element.
  t.tabTo = async (expression, {max = 400, back = false} = {}) => {
    for (let n = 0; n <= max; ++n) {
      if (await t.js(`(() => { let a = document.activeElement; while (a?.shadowRoot?.activeElement) a = a.shadowRoot.activeElement; const el = ${expression}; return !!el && (a === el || el.contains(a)); })()`)) return n;
      await t.key('Tab', {mods: back ? 8 : 0});
    }
    throw Error(`Tab did not reach ${expression.slice(0, 140)} in ${max} presses`);
  };

  // ---- Fetch interception (slow, late or failing responses)
  const rules = [];
  const arm = async () => {
    if (rules.length) await send('Fetch.enable', {patterns: rules.map(r => ({urlPattern: r.pattern, requestStage: r.stage}))});
    else await send('Fetch.disable');
  };
  t.hold = async (pattern, stage = 'Request') => { const r = {pattern: `${origin}${pattern}`, stage, held: []}; rules.push(r); await arm(); return r; };
  t.unhold = async rule => { rules.splice(rules.indexOf(rule), 1); await arm(); };
  t.next = (pattern, ms = 10000) => eventually(() => {
    const i = paused.findIndex(p => p.request.url.includes(pattern));
    return i >= 0 ? paused.splice(i, 1)[0] : null;
  }, `a held request for ${pattern}`, ms);
  t.pass = p => send(p.responseStatusCode || p.responseErrorReason ? 'Fetch.continueResponse' : 'Fetch.continueRequest', {requestId: p.requestId});
  t.fulfill = (p, status, body, type = 'text/plain') => send('Fetch.fulfillRequest', {requestId: p.requestId, responseCode: status, responseHeaders: [{name: 'Content-Type', value: type}], body: Buffer.from(body).toString('base64')});
  t.failRequest = (p, reason = 'Failed') => send('Fetch.failRequest', {requestId: p.requestId, errorReason: reason});

  t.shot = async name => {
    const {data} = await send('Page.captureScreenshot', {format: 'png'});
    await writeFile(`${output}/${name}.png`, Buffer.from(data, 'base64'));
    return data.length;
  };
  t.close = async () => {
    allTabs.delete(t);
    sessions.push({label, violations: violations.slice(), problems: problems.slice()});
    await cdp('Target.closeTarget', {targetId}).catch(() => {});
    // The tab that `hideTab` put in front of this one, if a red check left it there.
    if (t.cover) await cdp('Target.closeTarget', {targetId: t.cover}).catch(() => {});
  };
  allTabs.add(t);
  return t;
}

// ---------------------------------------------------------------- the named checks
const results = [];
const failedNames = [];
// WP-142: cells that assert the contract where a page does not meet it yet. Each entry is a pattern for the cell's name
// (without " #i") and the one-line reason with the finding's id. A known red cell prints KNOWN-RED instead of FAIL, is
// listed apart in the summary and does not fail the run; one that passes prints a NOTE, so that its entry is removed.
const KNOWN_RED = [
  [/^flow\.advance\.(live-update-on-the-todo-list|reconnect-after-the-tab-was-hidden)$|^item\.apply\.focus-follows-the-advance-button\./, 'B142-2: with a script the Items list never refreshes live (its filter form is a draft, so core.js says "changed elsewhere")'],
  [/^sidebar\.900x600\.light\.(mouse|touch)\.side-row-pop-overs$/, 'B161-3: in a window 600 px high the Labels pop-over of the item page is higher than 60 % of the window (390 px for a fine pointer, 426 px for a coarse one, against 360)'],
];
const knownRedOf = name => KNOWN_RED.find(([pattern]) => pattern.test(name.replace(/ #[0-9]+$/, '')))?.[1] ?? null;
const knownRed = [];
const knownGreen = [];
// Cells that were not run on purpose: each prints a SKIP line, and a BROWSER_ONLY filter that matches only these is not a typo.
const skipped = [];
// `names` are the names of the skipped cells: a BROWSER_ONLY that matches one of them selects a skipped cell, not a typo.
function skipLine(label, names, reason) {
  console.log(`SKIP ${label}: ${reason}`);
  if (!only || names.some(n => only.test(n))) skipped.push(label);
}
// BROWSER_REPEAT=N runs each selected check N times in this process (named "name #i"), to hunt a flake; checks that use a
// single-use fixture (a pool note, a flow todo) need that many of them. Unset (or empty), every check runs once under its own
// name. Only a whole number from 1 to 100 is accepted; anything else fails the run before Chrome starts.
async function check(name, run, options) {
  if (only && !only.test(name)) return;
  for (let i = 1; i <= REPEAT; ++i) await checkOnce(REPEAT > 1 ? `${name} #${i}` : name, run, options);
}
async function checkOnce(name, run, {timeout = 120000} = {}) {
  const started = Date.now();
  const before = new Set(allTabs);
  let outcome;
  try {
    await Promise.race([run(), delay(timeout).then(() => { throw Error(`the check took longer than ${timeout / 1000} s`); })]);
    outcome = {name, ok: true};
    console.log(`PASS ${name} (${Date.now() - started} ms)`);
    if (knownRedOf(name)) { knownGreen.push(name); console.log(`NOTE known-red cell passed: ${name} (${knownRedOf(name)})`); }
  } catch (e) {
    const message = String(e.message ?? e).split('\n').slice(0, 12).join('\n    ');
    const reason = knownRedOf(name);
    outcome = {name, ok: false, error: message, known: reason};
    if (reason) {
      knownRed.push([name, reason, message.split('\n')[0]]);
      console.log(`KNOWN-RED ${name}: ${reason}\n    ${message}`);
    } else {
      failedNames.push(name);
      console.log(`FAIL ${name}\n    ${message}`);
    }
  }
  // BROWSER_FAIL_SHOTS=1: a red cell leaves a screenshot of each tab it opened, for diagnosis.
  if (!outcome.ok && process.env.BROWSER_FAIL_SHOTS) {
    for (const t of [...allTabs]) if (!before.has(t)) await t.shot(`fail-${name.replace(/[^A-Za-z0-9.-]+/g, '_')}-${(t.label || 'tab').replace(/[^A-Za-z0-9.-]+/g, '_')}`).catch(() => {});
  }
  for (const t of [...allTabs]) if (!before.has(t)) await t.close();
  outcome.ms = Date.now() - started;
  results.push(outcome);
}
// Several assertions in one check: all are evaluated and listed together when any fails.
function collect() {
  const bad = [];
  return {
    bad,
    ok(cond, message) { if (!cond) bad.push(typeof message === 'function' ? message() : message); },
    eq(actual, expected, message) { if (JSON.stringify(actual) !== JSON.stringify(expected)) bad.push(`${message}: expected ${j(expected)}, saw ${j(actual)}`); },
    done() { if (bad.length) throw Error(bad.join('\n')); },
  };
}

const origins = Object.fromEntries(Object.entries(servers).map(([k, v]) => [k, v.origin]));
async function signIn(server) {
  const t = await openTab({origin: origins[server], label: `login ${server}`});
  try {
    await t.go('/login');
    await t.click(q('[name=name]')); await t.type('browser');
    await t.click(q('[name=password]')); await t.type('fake-test-password');
    await t.key('Enter');
    await t.until(`location.pathname !== '/login' && document.readyState === 'complete'`, `sign-in to ${server}`);
  } finally { await t.close(); }
}
const readFileOf = (server, rel) => readFile(`${servers[server].store}/${rel}`, 'utf8');
const bodyOf = text => { const i = text.indexOf('\n+++\n'); const b = text.slice(i + 5); return b.startsWith('\n') ? b.slice(1) : b; };

// ================================================================ M9: store-v12 checks
const N1 = '01M8RQKRF80000000000000001', T1 = '01M8RQKSEG0000000000000002', T2 = '01M8RQKTDR0000000000000003',
  T3 = '01M8RQKVD00000000000000004', T4 = '01M8RQKWC80000000000000005', T5 = '01M8RQKXBG0000000000000006',
  T6 = '01M8RQKYAR0000000000000007', T7 = '01M8RQKZA00000000000000008', N2 = '01M8RQM0980000000000000009';
const WIDTHS = [320, 390, 768, 1280];
const SCHEMES = ['light', 'dark'];
const variant = (touch) => (touch ? 'touch' : 'mouse');

// v1.3 (D40): Todos, Tree and Search are Items; their old addresses are 302s to these.
const plainPages = ['/board', '/items?kind=todo&state=open&sort=due', '/items', '/labels', '/labels/hpc', '/items?q=slurm&sort=best', '/workflows',
  `/items/${T1}`, `/items/${T3}`, `/items/${N2}`, `/items/${N1}`, `/items?root=${T1}`];
const editorPages = [`/items/${T1}/edit`, `/items/${N2}/edit`, '/items/new?kind=note', '/items/new?kind=todo',
  `/items/${T1}/stages/s20001/text`, `/items/${T1}/resources/ref001/note`, '/workflows/onboarding'];

const setPrefs = (t, prefs) => t.js(`localStorage.clear(); ${Object.entries(prefs).map(([k, v]) => `localStorage.setItem('noted.editor.${k}', '${v}')`).join(';')}`);
const cmRoot = (i = 0) => `${qa('textarea[data-editor]')}[${i}]?.nextElementSibling?.shadowRoot`;
const cmContent = (i = 0) => `${cmRoot(i)}?.querySelector('.cm-content')`;
const cmScroller = (i = 0) => `${cmRoot(i)}?.querySelector('.cm-scroller')`;
const inNormal = (i = 0) => `!!${cmRoot(i)}?.querySelector('.cm-fat-cursor')`;
const vimPanel = (i = 0) => `(${cmRoot(i)}?.querySelector('.cm-vim-panel')?.textContent ?? '').trim()`;
const textareaOf = (i = 0) => `${qa('textarea[data-editor]')}[${i}]`;
// v1.3: the editor page's bar holds an empty "Editor settings" group that the glue fills; the i-th group with switches.
const switchesOf = (i = 0) => `${qa('[role=group][aria-label="Editor settings"]')}.filter(g => g.childElementCount)[${i}]`;
const switchBtn = (name, i = 0) => `[...${switchesOf(i)}.querySelectorAll('button')].find(b => b.textContent.trim() === ${j(name)})`;
// Below 900 px the panes are "Write" and "Read" (v1.3, UI3-4; v1.2's "Preview" tab is "Read").
const paneBtn = name => `[...${q('[role=group][aria-label="Editor pane"]')}.querySelectorAll('button')].find(b => b.textContent.trim() === ${j(name)})`;
const mounted = (i = 0) => `${cmContent(i)} != null`;
// The editor shows its mode in a panel ("--NORMAL--", "--INSERT--"): wait until a mode is shown and two frames have drawn
// (the cursor layer is measured on a frame), then read the cursor. The wait resolves on either mode.
// A scroll gesture can still be running (touch flings, smooth scrolling) when its promise resolves: read the page
// position only once it has not moved for five frames in a row.
const scrollRest = t => t.js(`new Promise(done => { const m = document.querySelector('main'); let last = null, same = 0;
  const step = () => { same = m.scrollTop === last ? same + 1 : 0; last = m.scrollTop; same >= 5 ? done(last) : requestAnimationFrame(step); }; step(); })`);
const modeShown = (i = 0) => `/^--[A-Z -]+--$/.test(${vimPanel(i)})`;
const modeKnown = async (t, i = 0) => { await t.until(modeShown(i), `the mode of editor ${i} is shown`); await t.frames(); };

async function waitForEditor(t, i = 0) {
  await t.until(`${switchesOf(i)} != null`, 'the glue added the switches');
  const rich = await t.js(`${switchBtn('Editor', i)}.getAttribute('aria-pressed')`);
  if (rich === 'true') await t.until(mounted(i), 'the editor mounted');
  await t.frames();
  return rich === 'true';
}
// Opens, by real clicks on their summaries, the closed disclosures around an element, the outermost first (v1.3: a
// workflow stage's description sits in a "Description" disclosure).
async function openAround(t, expression) {
  for (let n = 0; n < 6; ++n) {
    const closed = `[...(function* (el) { for (let d = el?.parentElement?.closest('details'); d; d = d.parentElement?.closest('details')) yield d; })(${expression})].filter(d => !d.open).at(-1)`;
    if (!await t.js(`!!${closed}`)) return;
    await t.click(`${closed}.querySelector(':scope > summary')`);
    await t.frames();
  }
}
// Real focus by click, then Insert mode when Vim starts in Normal mode.
async function focusEditor(t, i = 0, {insert = true} = {}) {
  await openAround(t, textareaOf(i));
  if (await t.js(mounted(i))) {
    await t.click(cmContent(i));
    if (insert && await t.js(inNormal(i))) await t.type('i');
  } else await t.click(textareaOf(i));
}
const pageValue = (t, i = 0) => t.js(`${textareaOf(i)}.value`);
// §10.2 "Parent tree": "A row is highlighted over its whole width, from the left edge of the list to the right", on every
// page that draws the tree and at every width (from 900 px: below it the compact rules are not this milestone's). The
// expression gives the list's inner box and the rows a user sees in the list `list` (a branch's summary, a leaf's label,
// the item's own row): a row inside a closed fold is not shown and not measured. `own` is the item's own row (no radio),
// `second` a row with a second line ("in PARENT", or "and N below it" on the own row).
const treeRows = list => `(() => { const tl = ${list}; if (!tl) return null; const lr = tl.getBoundingClientRect();
  const inner = {left: lr.left + tl.clientLeft, right: lr.left + tl.clientLeft + tl.clientWidth};
  const rows = [...tl.querySelectorAll('summary, li > .ptree-row')].filter(el => el.checkVisibility()).map(el => { const r = el.getBoundingClientRect();
    return {title: el.querySelector('[title]')?.title ?? el.textContent.trim().slice(0, 30), left: r.left, right: r.right,
      own: !el.querySelector('input[type=radio]'), second: !!el.querySelector('.ptree-in')?.checkVisibility()}; });
  return {inner, rows}; })()`;
// Each row of `m` (from `treeRows`) spans the list's inner box, left and right within 1 px; `where` names the tree.
function rowsFillTheList(bad, m, where) {
  bad.ok(!!m && m.rows.length > 0, `the list of "${where}" shows no row`);
  for (const row of m?.rows ?? []) {
    bad.ok(Math.abs(row.left - m.inner.left) <= 1 && Math.abs(row.right - m.inner.right) <= 1,
      `the row "${row.title}" of "${where}" is not as wide as the list: ${Math.round(row.left)}..${Math.round(row.right)} in ${Math.round(m.inner.left)}..${Math.round(m.inner.right)}`);
  }
  const rows = m?.rows ?? [];
  console.log(`NOTE rows ${where}: ${rows.length} rows measured, the item's own row ${rows.some(r => r.own) ? 'among them' : 'not drawn'}, ${rows.filter(r => r.second && !r.own).length} with "in PARENT"`);
}

const cspKinds = new Map();
function cspCount(t) { return t.js('(window.__csp ?? []).length').then(n => Math.max(n, t.violations.length)); }

  for (const server of Object.keys(servers)) await signIn(server);
  const poolOf = async server => {
    const {readdir} = await import('node:fs/promises');
    const ids = new Map();
    for (const name of await readdir(`${servers[server].store}/items`)) {
      if (!name.endsWith('.md')) continue;
      const text = await readFile(`${servers[server].store}/items/${name}`, 'utf8');
      const title = /^title = "(.*)"$/m.exec(text)?.[1];
      if (title) ids.set(title, name.slice(0, -3));
    }
    return ids;
  };
  const pools = {editor: await poolOf('editor'), nojs: await poolOf('nojs'), preview: await poolOf('preview'), csp: await poolOf('csp')};
  let nextPool = {editor: 1, nojs: 1, csp: 1};
  const take = (server) => {
    const title = `Pool note ${String(nextPool[server]++).padStart(2, '0')}`;
    const id = pools[server].get(title);
    assert.ok(id, `the pool of notes that browser.rs made on ${server} is used up (${title} would be the next one): raise the note count of that server in browser.rs (CSP_NOTES for csp)`);
    return id;
  };

  // ------------------------------------------------------------ CSP: every page, every input
  for (const width of WIDTHS) for (const scheme of SCHEMES) for (const touch of [false, true]) for (const editor of ['off', 'on']) {
    await check(`csp.${width}px.${scheme}.${variant(touch)}.editor-${editor}`, async () => {
      const t = await openTab({origin: origins.layout, width, scheme, touch, label: 'csp'});
      await t.go('/board');
      await setPrefs(t, {rich: editor});
      const bad = collect();
      for (const page of editor === 'on' ? editorPages : [...plainPages, ...editorPages]) {
        const before = await cspCount(t);
        await t.go(page);
        await t.frames();
        if (editor === 'on' && page.includes('/edit')) await waitForEditor(t);
        const after = await cspCount(t);
        bad.ok(after === before, `loading ${page}: ${after - before} violation(s): ${j(t.violations.slice(before).map(v => v.text.slice(0, 130)))}`);
      }
      // Real input in the editor field of an item, kind by kind; each kind is counted on its own.
      await t.go(`/items/${N2}/edit`);
      const rich = await waitForEditor(t);
      const kinds = [];
      const input = async (kind, run) => {
        const before = await cspCount(t);
        await run();
        await t.frames();
        const delta = (await cspCount(t)) - before;
        kinds.push([kind, delta]);
        bad.ok(delta === 0, `input "${kind}": ${delta} violation(s) ${j(t.violations.slice(-delta || undefined).map(v => v.text.slice(0, 110)))}`);
      };
      await input('focus-by-click', () => focusEditor(t));
      await input('typed-keys', () => t.type('Typed words here'));
      await input('enter-adds-lines', async () => { for (const l of ['one', 'two', 'three']) { await t.key('Enter'); await t.type(l); } });
      await input('insertText-short', () => t.insert(' abc'));
      await input('insertText-multiline', () => t.insert('\nx\ny\nz'));
      await input('select-all-insertText-multiline', async () => { await t.selectAll(); await t.insert('AAA\nBBB\nCCC\nDDD\nEEE'); });
      await input('backspace-lines', async () => { await t.key('Backspace', {repeat: 12}); });
      if (rich) {
        // §10.3 "Defaults": Vim is on where (pointer: fine) matches and off elsewhere; the cell sets only `rich` (a touch cell
        // emulates a coarse pointer), so the default holds: the panel is waited for only where Vim is on, and absent where it is off.
        const vimOn = !touch;
        const panel = `!!${cmRoot()}?.querySelector('.cm-vim-panel')`;
        if (vimOn) await t.until(panel, 'the mounted editor shows its Vim panel');
        else bad.ok(!(await t.js(panel)), 'with Vim off the editor shows no Vim panel');
        await input('vim-normal-keys', async () => { await t.key('Escape'); await t.type('ggdGu'); });
      }
      cspKinds.set(`${width}/${scheme}/${variant(touch)}/editor-${editor}`, kinds.filter(([, n]) => n).map(([k, n]) => `${k}×${n}`));
      bad.done();
    });
  }

  // ------------------------------------------------------------ no horizontal scroll at 320 px
  const measureOverflow = `(() => {
    const main = document.querySelector('main');
    const offenders = [...document.querySelectorAll('body *')].filter(el => el.checkVisibility() && !el.closest('svg') &&
      el.getBoundingClientRect().right > innerWidth + 1 && !el.closest('[tabindex="0"]')).slice(0, 4)
      .map(el => el.tagName + (el.getAttribute('aria-label') ? '[' + el.getAttribute('aria-label') + ']' : '') + ' ' + Math.round(el.getBoundingClientRect().right));
    return {page: document.documentElement.scrollWidth - innerWidth, main: main ? main.scrollWidth - main.clientWidth : 0, offenders};
  })()`;
  // Opens by click every closed, shown disclosure of `main` that is not a pop-over, inside `scope` (a pop-over's
  // element, or all of `main`).
  async function openAllDisclosures(t, scope = null) {
    const inScope = scope === null ? 'true' : `${scope}.contains(el)`;
    for (let i = 0; i < 80; ++i) {
      const idx = await t.js(`(() => { const s = ${qa('main details:not([open]):not([data-pop]) > summary')}.filter(el => el.checkVisibility() && ${inScope});
        return s.length ? ${qa('main summary')}.indexOf(s[0]) : -1; })()`);
      if (idx < 0) return;
      await t.click(`((s => s.querySelector(':scope > strong') ?? s)(${qa('main summary')}[${idx}]))`, {left: true});
      await t.until(`${qa('main summary')}[${idx}].parentElement.open`, `a disclosure opened by click (${await t.page()}: ${await t.js(`${qa('main summary')}[${idx}].textContent.trim().slice(0, 40) + ' at ' + JSON.stringify(${qa('main summary')}[${idx}].getBoundingClientRect())`)})`);
    }
  }
  // v1.3 (§10.3 "Pop-over"): with a script one pop-over is open at a time, so each is opened by itself (with the
  // disclosures inside it), `measure` runs, and Esc closes it again.
  const popAt = i => `${qa('main details[data-pop]')}[${i}]`;
  async function eachPop(t, measure) {
    const count = await t.js(`${qa('main details[data-pop]')}.length`);
    for (let i = 0; i < count; ++i) {
      if (!await t.js(`${popAt(i)}.querySelector(':scope > summary').checkVisibility() && !${popAt(i)}.open`)) continue;
      await t.click(`${popAt(i)}.querySelector(':scope > summary')`);
      await t.until(`${popAt(i)}.open`, `pop-over ${i} opened by click (${await t.page()})`);
      await openAllDisclosures(t, popAt(i));
      await t.frames();
      await measure(await t.js(`${popAt(i)}.querySelector(':scope > summary').textContent.trim().slice(0, 40)`), i);
      await t.key('Escape');
      await t.until(`!${popAt(i)}.open`, `pop-over ${i} closed by Esc (${await t.page()})`);
    }
  }
  // §10.3 "Frame": the compact header and bottom bar are v1.2's: the body is as tall as the window and only `main`
  // scrolls, so the window itself never scrolls and the bottom bar stays at its bottom edge.
  for (const [width, touch] of [[320, true], [390, true], [1280, false]]) {
    await check(`layout.window-does-not-scroll.${width}px.${variant(touch)}`, async () => {
      const t = await openTab({origin: origins.layout, width, touch, label: 'window scroll'});
      const bad = collect();
      for (const page of [...plainPages, ...editorPages]) {
        await t.go(page);
        await t.frames();
        const m = await t.js(`(() => { const d = document.scrollingElement; const tall = [...document.querySelectorAll('body *')]
          .filter(el => el.getBoundingClientRect().bottom > innerHeight + 1 && ['absolute', 'fixed'].includes(getComputedStyle(el).position) && !document.querySelector('main')?.contains(el.offsetParent))
          .slice(0, 3).map(el => el.tagName + ' ' + JSON.stringify(el.textContent.trim().slice(0, 30)) + ' to ' + Math.round(el.getBoundingClientRect().bottom));
          return {range: d.scrollHeight - innerHeight, tall}; })()`);
        bad.ok(m.range <= 0, `${page}: the window scrolls by ${m.range}px (${j(m.tall)})`);
      }
      bad.done();
    });
  }
  for (const scheme of SCHEMES) for (const touch of [false, true]) for (const editor of ['off', 'on']) {
    await check(`layout.no-hscroll.320px.${scheme}.${variant(touch)}.editor-${editor}`, async () => {
      const t = await openTab({origin: origins.layout, width: 320, scheme, touch, label: 'hscroll'});
      await t.go('/board');
      await setPrefs(t, {rich: editor});
      const bad = collect();
      for (const page of [...plainPages, ...editorPages]) {
        await t.go(page);
        if (page.includes('/edit') || page.includes('/new') || page.includes('/text') || page.includes('/note') || page.includes('/workflows/')) await waitForEditor(t);
        await openAllDisclosures(t);
        await t.frames();
        const m = await t.js(measureOverflow);
        bad.ok(m.page <= 0 && m.main <= 0, `${page}: the page scrolls sideways (document +${m.page}px, main +${m.main}px; wide: ${j(m.offenders)})`);
        await eachPop(t, async (name) => {
          const o = await t.js(measureOverflow);
          bad.ok(o.page <= 0 && o.main <= 0, `${page} with the pop-over "${name}" open: the page scrolls sideways (document +${o.page}px, main +${o.main}px; wide: ${j(o.offenders)})`);
        });
      }
      bad.done();
    });
  }

  // ------------------------------------------------------------ the sidebar of the item page
  const sidebar = `${q('main aside[data-side]')}`;
  const stackedFields = `(() => {
    const aside = ${sidebar}; const box = aside.getBoundingClientRect(), cs = getComputedStyle(aside);
    const inner = box.width - parseFloat(cs.paddingLeft) - parseFloat(cs.paddingRight) - parseFloat(cs.borderLeftWidth) - parseFloat(cs.borderRightWidth);
    const fields = [...aside.querySelectorAll('input, select, textarea')].filter(el => el.checkVisibility() && !['hidden', 'checkbox', 'radio'].includes(el.type))
      .map(el => { const r = el.getBoundingClientRect(); return {name: el.name || el.type, x: r.x, y: r.y, w: r.width, bottom: r.bottom, right: r.right}; });
    return {width: box.width, inner, fields, scroll: aside.scrollWidth - aside.clientWidth, left: box.left, right: box.right};
  })()`;
  // v1.3 (§10.2 item page, §10.3 "Tokens" and "Pop-over"): the side column is `--side` wide (300 px, 340 from 1280, 360
  // from 1920) and its values are edited in the side rows' pop-overs (State, Labels, Due, Parent), one open at a time.
  // From 900 px a panel is 260 to 360 px wide, inside the window and at most 60 % of its height (M11: except the Parent
  // pop-over's Move panel, which follows §10.2 "Parent tree"; see the cell); in the compact layout
  // it stays in the flow, inside the side column. Its fields stay inside it, one per row, and Esc closes it and gives
  // the focus back to its summary. (v1.2's Move, Add label and Delete controls of the side column are gone.)
  const sidePops = qa('main aside[data-side] details[data-pop]');
  const panelFields = i => `(() => {
    const pop = ${sidePops}[${i}]; const panel = pop.querySelector(':scope > :not(summary)'); const box = panel.getBoundingClientRect();
    const fields = [...panel.querySelectorAll('input, select, textarea')].filter(el => el.checkVisibility() && !['hidden', 'checkbox', 'radio'].includes(el.type))
      .map(el => { const r = el.getBoundingClientRect(); return {name: el.name || el.type, x: r.x, y: r.y, w: r.width, bottom: r.bottom, right: r.right}; });
    const name = [...pop.querySelector(':scope > summary').childNodes].filter(n => !n.hasAttribute?.('aria-hidden')).map(n => n.textContent).join('').trim();
    const list = panel.querySelector('[data-tree]');
    const rect = el => { if (!el) return null; const r = el.getBoundingClientRect(); return {x: r.x, y: r.y, right: r.right, bottom: r.bottom, w: r.width}; };
    // Whether a click at the centre of the element hits it (or something inside it), with nothing scrolled first.
    const hits = el => { if (!el) return false; const r = el.getBoundingClientRect(); const at = document.elementFromPoint(r.x + r.width / 2, r.y + r.height / 2); return !!at && el.contains(at); };
    const moveButton = panel.querySelector('button[name=action][value=to]'), cancelLink = panel.querySelector('a[data-cancel]');
    const tree = list && (() => {
      const lcs = getComputedStyle(list), px = v => parseFloat(v) || 0, lr = list.getBoundingClientRect();
      const frame = lcs.boxSizing === 'border-box' ? 0 : px(lcs.paddingTop) + px(lcs.paddingBottom) + px(lcs.borderTopWidth) + px(lcs.borderBottomWidth);
      // The parts of the panel, by hook, role and name: the Find field, the lines "Now under" and "Chosen" (a line is the
      // paragraph of a bdi, named by its key), the list, the link "Wider view" and the two buttons.
      const shown = el => el && el.checkVisibility();
      const lines = [...panel.querySelectorAll('p')].filter(p => p.querySelector('bdi') && shown(p))
        .map(p => [p.firstElementChild?.textContent.trim() || 'a line', p]);
      const parts = [['Find', panel.querySelector('[data-tree-search]')], ...lines, ['the list', list],
        ['Wider view', panel.querySelector('a[href$="/move"]')], ['Move', moveButton], ['Cancel', cancelLink]]
        .filter(([, el]) => shown(el)).map(([what, el]) => ({what, ...rect(el)}));
      // The rows of the list (a branch's summary, a leaf's label, the item's own row), each highlighted over its whole width.
      const {inner, rows} = ${treeRows('list')};
      const pcs = getComputedStyle(panel);
      const content = {left: box.left + px(pcs.borderLeftWidth) + px(pcs.paddingLeft), right: box.right - px(pcs.borderRightWidth) - px(pcs.paddingRight)};
      return {listMax: parseFloat(lcs.maxHeight), listOverflow: lcs.overflowY, listHeight: lr.height - frame,
        top: box.top, bottom: box.bottom, rem: parseFloat(getComputedStyle(document.documentElement).fontSize),
        vh: innerHeight, shadow: pcs.boxShadow, move: rect(moveButton), cancel: rect(cancelLink),
        moveHit: hits(moveButton), cancelHit: hits(cancelLink), parts, inner, rows, content};
    })();
    return {name, left: box.left, right: box.right, width: box.width, height: box.height, fields, tree};
  })()`;
  // The page's two scrollers (the document and `main`, B142-5): their scroll heights and offsets.
  const pageScroll = `(() => { const d = document.scrollingElement, m = document.querySelector('main');
    return {docHeight: d.scrollHeight, docY: d.scrollTop, mainHeight: m?.scrollHeight ?? 0, mainY: m?.scrollTop ?? 0}; })()`;
  // `pops`: 'all', 'parent' (only the pop-over with the tree) or 'others' (all but that one). Returns how many were measured.
  async function eachSidePop(t, measure, pops = 'all') {
    const count = await t.js(`${sidePops}.length`);
    let measured = 0;
    for (let i = 0; i < count; ++i) {
      if (pops !== 'all' && await t.js(`!!${sidePops}[${i}].querySelector('[data-tree]')`) !== (pops === 'parent')) continue;
      ++measured;
      const summary = `${sidePops}[${i}].querySelector(':scope > summary')`;
      await t.reveal(summary);
      const closed = await t.js(pageScroll);
      await t.click(summary);
      await t.until(`${sidePops}[${i}].open`, `side pop-over ${i} opened by click`);
      await t.frames();
      await measure(await t.js(panelFields(i)), i, {closed, open: await t.js(pageScroll)});
      await t.key('Escape');
      await t.until(`!${sidePops}[${i}].open`, `side pop-over ${i} closed by Esc`);
      await t.until(`document.activeElement === ${summary}`, `the focus is back on side pop-over ${i}'s summary after Esc`);
    }
    return measured;
  }
  const expectedSidebar = w => (w >= 1920 ? 360 : w >= 1280 ? 340 : w >= 900 ? 300 : null);
  // The matrix: every width with the fine pointer in light; dark at 900 and 1280; the coarse pointer at 900, 1100, 1279
  // and 1280 (the Parent pop-over is in the flow from 900 to 1279 px). The window is 844 px high. In a window 600 px
  // high, where the 60 % bound of §10.3 really clamps the Parent pop-over, the Parent pop-over has cells of its own
  // (`parent-pop-over`, at 900 and 1100 px, light, both pointers) and the other side pop-overs (State, Labels, Due)
  // theirs at 900 px (`side-row-pop-overs`, B161-3), so that neither finding masks the other.
  const sidebarCells = [];
  for (const width of [899, 900, 1100, 1279, 1280, 1600, 1920]) for (const scheme of SCHEMES) for (const touch of [false, true]) {
    if (scheme === 'dark' && width !== 900 && width !== 1280) continue;
    if (touch && ![900, 1100, 1279, 1280].includes(width)) continue;
    sidebarCells.push({width, height: 844, scheme, touch, pops: 'all', name: `sidebar.${width}px.${scheme}.${variant(touch)}.side-row-pop-overs`});
  }
  for (const width of [900, 1100]) for (const touch of [false, true]) {
    sidebarCells.push({width, height: 600, scheme: 'light', touch, pops: 'parent', name: `sidebar.${width}x600.light.${variant(touch)}.parent-pop-over`});
  }
  for (const touch of [false, true]) {
    sidebarCells.push({width: 900, height: 600, scheme: 'light', touch, pops: 'others', name: `sidebar.900x600.light.${variant(touch)}.side-row-pop-overs`});
  }
  const sideNames = ['Change state', 'Edit labels', 'Change due date', 'Change parent'];
  const sideNamesOf = {all: sideNames, parent: sideNames.slice(3), others: sideNames.slice(0, 3)};
  for (const {width, height, scheme, touch, pops, name} of sidebarCells) {
    await check(name, async () => {
      const t = await openTab({origin: origins.layout, width, height, scheme, touch, label: 'sidebar'});
      await t.go(`/items/${T1}`);
      const m = await t.js(stackedFields);
      const bad = collect();
      const want = expectedSidebar(width);
      if (want) bad.ok(Math.abs(m.width - want) <= 1, `the side column is ${m.width}px wide at ${width}px, expected ${want}px`);
      else bad.ok(m.width > width * 0.6, `below 900px the side column is stacked under the body; the box is ${m.width}px at ${width}px`);
      bad.ok(m.scroll <= 0, `the side column scrolls sideways by ${m.scroll}px`);
      const names = [];
      const count = await eachSidePop(t, async (p, _i, scroll) => {
        names.push(p.name);
        bad.ok(/parent/i.test(p.name) === !!p.tree, `the tree (data-tree) is in the Parent pop-over and only there; "${p.name}" ${p.tree ? 'has' : 'lacks'} one`);
        if (want && p.tree) {
          // M11 (§10.2 "Parent tree", §10.3 "Pop-over", Q36): the Move panel is the one exception. Below 1280 px it is in
          // the flow of the side column; from 1280 px an overlay "of up to min(30rem, 40vw) that lies over the main column at
          // the right edge of the side column, with the shadow and border of the M10 overlays". Its list scrolls inside it
          // (max-height min(20rem, 40vh), min(22rem, 40vh) from 1280 px), "so that [Move] and [Cancel] stay in view".
          // From 1280 px the exception is read as the whole rule (the orchestrator's decision on R161-3): §10.3 "Pop-over"
          // says "260 to 360 px wide, at most 60 % of the window high, scrolling, with `--shadow` (the Move panel of the
          // parent tree is the one exception from 1280 px: §10.2 "Parent tree")", and §10.2's height rule is "The tree's list
          // scrolls inside the panel (`max-height` of `min(20rem, 40vh)`, `min(22rem, 40vh)` from 1280 px), never the page,
          // so that [Move] and [Cancel] stay in view while the panel is open". So no 60 % bound from 1280 px, for any
          // pointer; instead the panel lies inside the window, the list's overflow scrolls, and opening the panel neither
          // scrolls nor grows the page.
          const {rem, vh, listMax, listOverflow, move, cancel} = p.tree;
          bad.ok(p.left >= -1 && p.right <= width + 1, `the panel of "${p.name}" leaves the window (${Math.round(p.left)}..${Math.round(p.right)} of ${width})`);
          const wantList = Math.min((width >= 1280 ? 22 : 20) * rem, 0.4 * vh);
          bad.ok(Math.abs(listMax - wantList) <= 1, `the tree's list of "${p.name}" has a max-height of ${listMax}px, expected ${Math.round(wantList)}px at ${width}px`);
          if (width >= 1280) {
            const cap = Math.min(30 * rem, 0.4 * width);
            bad.ok(p.width <= cap + 1, `the panel of "${p.name}" is ${Math.round(p.width)}px wide, more than min(30rem, 40vw) = ${Math.round(cap)}px`);
            bad.ok(Math.abs(p.right - m.right) <= 1, `the panel of "${p.name}" ends at ${Math.round(p.right)}px, not at the side column's right edge ${Math.round(m.right)}px`);
            bad.ok(p.left < m.left - 1, `the panel of "${p.name}" does not lie over the main column (${Math.round(p.left)}..${Math.round(p.right)}, column ${Math.round(m.left)}..${Math.round(m.right)})`);
            bad.ok(p.tree.shadow && p.tree.shadow !== 'none', `the overlay of "${p.name}" has no shadow`);
            for (const [what, r] of [['Move', move], ['Cancel', cancel]]) {
              bad.ok(r && r.w > 0 && r.y >= 0 && r.bottom <= vh + 1 && r.x >= -1 && r.right <= width + 1, `${what} of "${p.name}" is not in view while the panel is open: ${j(r)}`);
            }
            bad.ok(p.tree.top >= -1 && p.tree.bottom <= vh + 1, `the panel of "${p.name}" leaves the window vertically (${Math.round(p.tree.top)}..${Math.round(p.tree.bottom)} of ${vh})`);
            bad.ok(['auto', 'scroll'].includes(listOverflow), `the tree's list of "${p.name}" does not scroll: overflow-y is ${j(listOverflow)}`);
            bad.eq(scroll.open, scroll.closed, `opening "${p.name}" scrolls or grows the page (the document and main: scroll height and offset)`);
          } else {
            // Below 1280 px the exception does not hold: the panel is a §10.3 pop-over panel, in the side column.
            bad.ok(p.left >= m.left - 1 && p.right <= m.right + 1, `below 1280px the panel of "${p.name}" leaves the side column (${Math.round(p.left)}..${Math.round(p.right)} in ${Math.round(m.left)}..${Math.round(m.right)})`);
            bad.ok(p.width >= 259 && p.width <= 361, `the panel of "${p.name}" is ${Math.round(p.width)}px wide, not 260 to 360 px`);
            bad.ok(p.height <= 0.6 * t.height + 1, `the panel of "${p.name}" is ${Math.round(p.height)}px high, more than 60 % of ${t.height}px`);
            // §10.2 "Parent tree": "The tree's list scrolls inside the panel (`max-height` of `min(20rem, 40vh)` …), never
            // the page, so that [Move] and [Cancel] stay in view while the panel is open". In view means a click lands:
            // the button is what the window has at its centre, with nothing scrolled first.
            for (const [what, r, hit] of [['Move', move, p.tree.moveHit], ['Cancel', cancel, p.tree.cancelHit]]) {
              bad.ok(r && r.w > 0 && r.y >= 0 && r.bottom <= vh + 1 && r.x >= -1 && r.right <= width + 1, `${what} of "${p.name}" is not in view while the panel is open: ${j(r)}`);
              bad.ok(hit, `${what} of "${p.name}" cannot be hit at its centre (elementFromPoint gives something else) at ${j(r)}; the parts: ${j(p.tree.parts)}`);
            }
            // The panel is the Find field, the lines, the list, "Wider view" and the buttons, one under the other
            // (§10.2 "Parent tree" (1)): none paints over another, and each is inside the panel (§10.3 "Pop-over").
            const parts = p.tree.parts;
            for (const part of parts) {
              bad.ok(part.x >= p.left - 1 && part.right <= p.right + 1 && part.y >= p.tree.top - 1 && part.bottom <= p.tree.bottom + 1,
                `${part.what} of "${p.name}" lies outside its panel: ${j(part)} in ${j({x: p.left, y: p.tree.top, right: p.right, bottom: p.tree.bottom})}`);
            }
            for (let a = 0; a < parts.length; ++a) for (let b = a + 1; b < parts.length; ++b) {
              const [u, v] = [parts[a], parts[b]];
              const overlap = Math.min(u.right, v.right) - Math.max(u.x, v.x) > 1 && Math.min(u.bottom, v.bottom) - Math.max(u.y, v.y) > 1;
              bad.ok(!overlap, `${u.what} and ${v.what} of "${p.name}" overlap: ${j(u)} and ${j(v)}`);
            }
            bad.ok(['auto', 'scroll'].includes(listOverflow), `the tree's list of "${p.name}" does not scroll: overflow-y is ${j(listOverflow)}`);
            bad.ok(p.tree.listHeight <= listMax + 1, `the tree's list of "${p.name}" is ${Math.round(p.tree.listHeight)}px high, more than its max-height ${Math.round(listMax)}px`);
            // The page itself does not scroll. (`main` may: parents.js brings the opened form into view with
            // `scrollIntoView({block: 'nearest'})`; the contract does not forbid that below 1280 px, so the NOTE prints it.)
            bad.eq(scroll.open.docY, scroll.closed.docY, `opening "${p.name}" scrolls the page (document.scrollingElement.scrollTop)`);
            // (The contract says nothing of the Find field's or the list's width in the panel; that is printed as a
            // NOTE, not asserted.)
            const widthOf = what => parts.find(x => x.what === what);
            const [findBox, listBox] = [widthOf('Find'), widthOf('the list')];
            console.log(`NOTE sidebar ${width}x${t.height} ${variant(touch)}: panel content ${Math.round(p.tree.content.left)}..${Math.round(p.tree.content.right)}, Find ${findBox ? `${Math.round(findBox.x)}..${Math.round(findBox.right)}` : 'hidden'}, list ${listBox ? `${Math.round(listBox.x)}..${Math.round(listBox.right)}` : 'none'}, panel ${Math.round(p.height)}px high, list ${Math.round(p.tree.listHeight)}px of max ${Math.round(listMax)}px, main scrolled by ${Math.round(scroll.open.mainY - scroll.closed.mainY)}px on opening`);
          }
          // At every width from 900 px, in the flow and as the overlay: each row shown spans the list's inner box.
          rowsFillTheList(bad, p.tree, p.name);
        } else if (want) {
          bad.ok(p.width >= 259 && p.width <= 361, `the panel of "${p.name}" is ${Math.round(p.width)}px wide, not 260 to 360 px`);
          bad.ok(p.left >= -1 && p.right <= width + 1, `the panel of "${p.name}" leaves the window (${Math.round(p.left)}..${Math.round(p.right)} of ${width})`);
          bad.ok(p.height <= 0.6 * t.height + 1, `the panel of "${p.name}" is ${Math.round(p.height)}px high, more than 60 % of ${t.height}px`);
        } else {
          bad.ok(p.left >= m.left - 1 && p.right <= m.right + 1, `the panel of "${p.name}" leaves the side column (${Math.round(p.left)}..${Math.round(p.right)} in ${Math.round(m.left)}..${Math.round(m.right)})`);
        }
        for (const f of p.fields) bad.ok(f.x >= p.left - 1 && f.right <= p.right + 1, `field ${f.name} of "${p.name}" leaves its panel (${Math.round(f.x)}..${Math.round(f.right)} in ${Math.round(p.left)}..${Math.round(p.right)})`);
        const sorted = [...p.fields].sort((a, b) => a.y - b.y);
        for (let i = 1; i < sorted.length; ++i) bad.ok(sorted[i].y >= sorted[i - 1].bottom - 1, `fields ${sorted[i - 1].name} and ${sorted[i].name} of "${p.name}" share a row`);
        const o = await t.js(measureOverflow);
        bad.ok(o.page <= 0, `the page scrolls sideways by ${o.page}px with "${p.name}" open`);
        if ((width === 1280 || width === 900) && height === 844 && /labels/i.test(p.name)) await t.shot(`sidebar-open-${width}-${scheme}-${variant(touch)}`);
      }, pops);
      bad.eq(names, sideNamesOf[pops], pops === 'all' ? 'the side rows that edit a value: State, Labels, Due and Parent, in the page order'
        : `the side pop-overs this cell measures (${pops}), in the page order`);
      bad.ok(count === names.length, 'every side pop-over was measured');
      bad.done();
    });
  }
  for (const scheme of SCHEMES) {
    await check(`sidebar.shot-390px.${scheme}.touch`, async () => {
      const t = await openTab({origin: origins.layout, width: 390, scheme, touch: true, label: 'sidebar shot'});
      await t.go(`/items/${T1}`);
      const m = await t.js(stackedFields);
      const bad = collect();
      await eachSidePop(t, async (p) => {
        const o = await t.js(measureOverflow);
        bad.ok(o.page <= 0, `the page scrolls sideways by ${o.page}px at 390px with "${p.name}" open`);
        for (const f of p.fields) bad.ok(f.x >= m.left - 1 && f.right <= m.right + 1, `field ${f.name} of "${p.name}" leaves the side column at 390px`);
        if (/labels/i.test(p.name)) {
          await t.js(`(${sidebar}).scrollIntoView({block: 'start', behavior: 'instant'})`);
          await t.frames();
          const bytes = await t.shot(`sidebar-390-${scheme}`);
          bad.ok(bytes > 2000, `the 390px shot of the open Labels pop-over is empty (${bytes} bytes)`);
        }
      });
      bad.done();
    });
  }


// ================================================================ M9: the editor
const TYPED = 'First line\nSecond `code` and *em*\n\n# Heading\nLast word';
const saveOf = form => `[...${form}.querySelectorAll('button')].find(b => b.textContent.trim() === 'Save')`;
const itemForm = q('form[data-draft]');
const hasPost = (t, path) => t.requests.filter(r => r.method === 'POST' && r.path === path);
const formNames = body => [...new URLSearchParams(body ?? '').keys()].filter(k => !k.startsWith('revision-')).sort();
const wideVariants = [[320, true], [390, true], [768, true], [768, false], [1280, false], [1280, true]];
const poolBody = async (server, id) => bodyOf(await readFileOf(server, `items/${id}.md`));
const editorStatus = (t, i = 0) => t.js(`({disabled: ${switchesOf(i)}.querySelector('button').disabled, mounted: ${mounted(i)}})`);

for (const [width, touch] of wideVariants) for (const vim of ['on', 'off']) {
  await check(`editor.stored-as-typed.${width}px.${variant(touch)}.vim-${vim}`, async () => {
    const id = take('editor');
    const t = await openTab({origin: origins.editor, width, touch, label: 'typed'});
    await t.go('/board');
    await setPrefs(t, {rich: 'on', vim, preview: 'off'});
    await t.go(`/items/${id}/edit`);
    assert.ok(await waitForEditor(t), 'the editor mounted');
    await focusEditor(t);
    await t.selectAll();
    await t.type(TYPED);
    await t.until(`${textareaOf()}.value === ${j(TYPED)}`, 'the textarea holds the typed text');
    await t.submitted(() => t.click(saveOf(itemForm)), 'Save', 200);
    assert.equal(await poolBody('editor', id), TYPED, 'the stored body');
  });
}
for (const [width, touch] of wideVariants) {
  await check(`editor.stored-as-typed.textarea.${width}px.${variant(touch)}`, async () => {
    const id = take('editor');
    const t = await openTab({origin: origins.editor, width, touch, label: 'typed textarea'});
    await t.go('/board');
    await setPrefs(t, {rich: 'off', preview: 'off'});
    await t.go(`/items/${id}/edit`);
    await t.until(`${switchesOf()} != null`);
    assert.equal(await t.js(mounted()), false, 'the editor is off');
    await t.click(textareaOf());
    await t.selectAll();
    await t.type(TYPED);
    await t.submitted(() => t.click(saveOf(itemForm)), 'Save', 200);
    assert.equal(await poolBody('editor', id), TYPED, 'the stored body');
  });
}

// ---------------------------------------------------------------- the three switches
for (const touch of [false, true]) {
  await check(`editor.switches-and-remembered-choice.${variant(touch)}`, async () => {
    const id = take('editor');
    const t = await openTab({origin: origins.editor, width: touch ? 390 : 1280, touch, label: 'switches'});
    await t.go('/board');
    await t.js('localStorage.clear()');
    await t.go(`/items/${id}/edit`);
    await t.until(`${switchesOf()} != null`);
    const state = () => t.js(`(() => { const g = ${switchesOf()}; const b = n => [...g.querySelectorAll('button')].find(x => x.textContent.trim() === n);
      return {editor: b('Editor')?.getAttribute('aria-pressed'), vim: b('Vim')?.getAttribute('aria-pressed') ?? 'absent', vimShown: !!b('Vim')?.checkVisibility(),
        preview: b('Preview')?.getAttribute('aria-pressed'), mounted: ${mounted()},
        stored: ['rich', 'vim', 'preview'].map(k => localStorage.getItem('noted.editor.' + k))}; })()`);
    const bad = collect();
    const first = await state();
    bad.eq([first.editor, first.preview], touch ? ['false', 'true'] : ['true', 'true'], 'default Editor and Preview');
    bad.eq(first.vim === 'true' && first.vimShown, !touch, 'default Vim (on where the pointer is fine, off elsewhere)');
    bad.eq(first.mounted, !touch, 'default: editor mounted only where the pointer is fine');
    // Change each switch by a real click; the choice is kept across a load.
    await t.click(switchBtn('Editor'));
    await t.until(`${switchBtn('Editor')}.getAttribute('aria-pressed') === ${touch ? "'true'" : "'false'"}`);
    if (touch) await t.until(mounted(), 'the editor mounts after the Editor switch');
    await t.click(switchBtn('Preview'));
    await t.until(`${switchBtn('Preview')}.getAttribute('aria-pressed') === 'false'`);
    if (await t.js(`!!${switchBtn('Vim')}?.checkVisibility()`)) await t.click(switchBtn('Vim'));
    const changed = await state();
    await t.go(`/items/${id}/edit`);
    await t.until(`${switchesOf()} != null`);
    const kept = await state();
    bad.eq(kept.stored, changed.stored, 'localStorage keeps the choices');
    bad.eq([kept.editor, kept.preview, kept.vim], [changed.editor, changed.preview, changed.vim], 'the switches after a load');
    bad.ok(kept.stored.every(v => v === null || v === 'on' || v === 'off'), `stored values are "on" or "off": ${j(kept.stored)}`);
    // A kept choice wins over the default; turning the editor off keeps the text and the focus.
    await setPrefs(t, {rich: 'on', vim: 'off', preview: 'on'});
    await t.go(`/items/${id}/edit`);
    await t.until(mounted(), 'a kept "on" wins on a coarse pointer too');
    await focusEditor(t);
    const beforeKept = await pageValue(t);
    await t.type('kept');
    await t.click(switchBtn('Editor'));
    await t.until(`!${mounted()} && ${switchBtn('Editor')}.getAttribute('aria-pressed') === 'false'`);
    bad.eq((await pageValue(t)).replace('kept', ''), beforeKept, 'the textarea shows the text after the editor is turned off: what it held, with "kept" typed in once and nothing else changed');
    bad.done();
  });
}

// ---------------------------------------------------------------- a bundle that does not load
for (const kind of ['network error', 'status 500', 'not javascript']) {
  await check(`editor.bundle-fails.${kind.replace(/ /g, '-')}.textarea-editable`, async () => {
    const id = take('editor');
    const t = await openTab({origin: origins.editor, width: 1280, label: 'bundle fails'});
    await t.go('/board');
    await setPrefs(t, {rich: 'on', vim: 'on', preview: 'off'});
    const rule = await t.hold('/static/editor.js');
    await t.go(`/items/${id}/edit`, 0).catch(() => {});
    const held = await t.next('/static/editor.js');
    if (kind === 'network error') await t.failRequest(held);
    else if (kind === 'status 500') await t.fulfill(held, 500, 'broken');
    else await t.fulfill(held, 200, 'this is not javascript (', 'text/javascript');
    await t.until(`${switchesOf()} != null`, 'the glue added the switches');
    await t.until(`${switchesOf()}.querySelector('button').textContent.includes('Editor not loaded')`, 'the switch reads "Editor not loaded"');
    const s = await editorStatus(t);
    const bad = collect();
    bad.eq(s.mounted, false, 'no editor is mounted');
    bad.eq(s.disabled, true, 'the Editor switch is disabled');
    bad.ok(await t.js(`${textareaOf()}.checkVisibility() && !${textareaOf()}.disabled && !${textareaOf()}.readOnly`), 'the textarea is visible and editable');
    await t.unhold(rule);
    await t.click(textareaOf());
    await t.selectAll();
    await t.type(TYPED);
    await t.submitted(() => t.click(saveOf(itemForm)), 'Save', 200);
    bad.eq(await poolBody('editor', id), TYPED, 'the typed text is stored');
    bad.done();
  });
}

// ---------------------------------------------------------------- Vim commands and Esc
async function vimEditPage(t, server, id, {vim = 'on', preview = 'off', path} = {}) {
  await t.go('/board');
  await setPrefs(t, {rich: 'on', vim, preview});
  await t.go(path ?? `/items/${id}/edit`);
  assert.ok(await waitForEditor(t), 'the editor mounted');
}
// Escape, then an Ex command; the panel text is what vim shows afterwards.
async function ex(t, command) { await t.key('Escape'); await t.type(command); await t.key('Enter'); }
const titleInput = q('form[data-draft] input[name=title]');

for (const command of [':w', ':wq', ':x']) {
  await check(`vim.${command.slice(1)}.saves-like-the-save-button`, async () => {
    const t = await openTab({origin: origins.editor, width: 1280, label: 'ex save'});
    // The Save button, by a real click: the names of the fields the server gets.
    const clicked = take('editor');
    await vimEditPage(t, 'editor', clicked);
    await focusEditor(t); await t.selectAll(); await t.type(TYPED);
    await t.submitted(() => t.click(saveOf(itemForm)), 'Save click', 200);
    const clickedPost = hasPost(t, `/items/${clicked}`).at(-1);
    const id = take('editor');
    await vimEditPage(t, 'editor', id);
    await focusEditor(t); await t.selectAll(); await t.type(TYPED);
    const before = hasPost(t, `/items/${id}`).length;
    await t.submitted(() => ex(t, command), `${command}`, 200);
    const posts = hasPost(t, `/items/${id}`);
    const bad = collect();
    bad.eq(posts.length - before, 1, `POSTs of ${command}`);
    bad.eq(formNames(posts.at(-1)?.body), formNames(clickedPost?.body), `fields of the POST after ${command} against a click on Save`);
    bad.eq(await poolBody('editor', id), TYPED, 'the stored body');
    bad.eq(await t.page(), `/items/${id}`, 'the page after the save (it leaves the editor)');
    bad.done();
  });
}

await check('vim.q.leaves-when-clean', async () => {
  const id = take('editor');
  const t = await openTab({origin: origins.editor, width: 1280, label: ':q clean'});
  await vimEditPage(t, 'editor', id);
  await focusEditor(t, 0, {insert: false});
  await t.submitted(() => ex(t, ':q'), ':q', 200);
  assert.equal(await t.page(), `/items/${id}`, ':q followed Cancel');
});

await check('vim.q.refused-when-only-the-title-changed.then-q!-leaves', async () => {
  const id = take('editor');
  const t = await openTab({origin: origins.editor, width: 1280, label: ':q title'});
  await vimEditPage(t, 'editor', id);
  await t.click(titleInput);
  await t.type(' changed');
  await focusEditor(t, 0, {insert: false});
  await ex(t, ':q');
  await t.until(`${vimPanel()}.includes('unsaved changes')`, 'vim says "unsaved changes"').catch(() => {});
  const panel = await t.js(vimPanel());
  const bad = collect();
  bad.ok(/unsaved changes/.test(panel) && /:w saves/.test(panel) && /:q! discards/.test(panel), `the command line says "unsaved changes · :w saves · :q! discards"; it says ${j(panel)}`);
  bad.eq(await t.page(), `/items/${id}/edit`, 'still on the edit page after :q');
  const stored = await readFileOf('editor', `items/${id}.md`);
  await t.submitted(() => ex(t, ':q!'), ':q!', 200);
  bad.eq(await t.page(), `/items/${id}`, ':q! leaves for the cancel link');
  bad.eq(await readFileOf('editor', `items/${id}.md`), stored, ':q! leaves the stored item as it was');
  bad.done();
});

await check('vim.q.refused-on-a-409-page.then-q!-leaves', async () => {
  const id = take('editor');
  const a = await openTab({origin: origins.editor, width: 1280, label: '409 A'});
  await vimEditPage(a, 'editor', id);
  await focusEditor(a, 0, {insert: false});
  // Another writer, by the page itself: the title changes in a second tab.
  const b = await openTab({origin: origins.editor, width: 1280, label: '409 B'});
  await b.go(`/items/${id}/edit`);
  await b.until(`${titleInput} != null`);
  await b.click(titleInput); await b.selectAll(); await b.type('Changed elsewhere');
  await b.submitted(() => b.click(saveOf(itemForm)), 'B save', 200);
  // A types in its editor and saves: the stale hash gets a 409 that shows the typed text.
  await focusEditor(a, 0); await a.selectAll(); await a.type('Typed in A');
  await a.submitted(() => a.click(saveOf(itemForm)), 'A save', 409);
  assert.ok(await waitForEditor(a), 'the 409 page mounts the editor');
  await focusEditor(a, 0, {insert: false});
  await ex(a, ':q');
  await a.until(`${vimPanel()}.includes('unsaved')`, 'vim refuses').catch(() => {});
  const bad = collect();
  const panel = await a.js(vimPanel());
  bad.ok(/unsaved changes/.test(panel), `:q on the 409 page says "unsaved changes"; it says ${j(panel)}`);
  bad.eq(await a.status(), 409, 'still on the 409 page' + await a.diagnose(409));
  bad.ok(await a.js(`!!document.querySelector('form[data-unsaved]')`), 'the form carries data-unsaved');
  bad.eq(await a.js(`${textareaOf()}.value`), 'Typed in A', 'the typed text is shown again');
  await a.submitted(() => ex(a, ':q!'), ':q!', 200);
  bad.eq(await a.page(), `/items/${id}`, ':q! leaves');
  bad.done();
});

for (const mode of ['vim-on', 'vim-off']) {
  await check(`editor.ctrl-or-cmd-s-saves.${mode}`, async () => {
    const id = take('editor');
    const t = await openTab({origin: origins.editor, width: 1280, label: 'ctrl-s'});
    await vimEditPage(t, 'editor', id, {vim: mode === 'vim-on' ? 'on' : 'off'});
    await focusEditor(t); await t.selectAll(); await t.type(TYPED);
    await t.submitted(() => t.chord('s', COMMAND), 'Cmd-S', 200);
    assert.equal(await poolBody('editor', id), TYPED);
  });
}

await check('vim.esc-stays-in-the-editor-and-does-not-reach-the-page', async () => {
  const id = take('editor');
  const t = await openTab({origin: origins.editor, width: 1280, label: 'esc'});
  await vimEditPage(t, 'editor', id);
  await t.js(`window.__esc = 0; document.addEventListener('keydown', e => { if (e.key === 'Escape') __esc++; });
    window.addEventListener('keydown', e => { if (e.key === 'Escape') __esc++; })`);
  await focusEditor(t);
  await t.type('abc');
  await t.key('Escape');
  await modeKnown(t);
  const bad = collect();
  bad.ok(await t.js(inNormal()), 'Esc gives Normal mode');
  bad.eq(await t.js('window.__esc'), 0, 'Escape keydowns that reached the document or the window (with vim on)');
  bad.ok(await t.js(`!!${cmRoot()}?.activeElement`), 'the focus stays in the editor');
  // With vim off the page may see Escape; that is not asserted.
  bad.done();
});

// ---------------------------------------------------------------- several editors of one form
const wfSave = `[...document.querySelectorAll('form[data-draft][action="/workflows/onboarding"] button')].find(b => b.textContent.trim().startsWith('Save') && !b.hasAttribute('form') && !b.name)`;
const wfForm = q('form[data-draft][action="/workflows/onboarding"]');
for (const again of [false, true]) {
  await check(`workflow.two-description-fields.share-q-and-w${again ? '.after-off-and-on' : ''}`, async () => {
    const t = await openTab({origin: origins.editor, width: 1280, label: 'workflow'});
    await t.go('/board');
    await setPrefs(t, {rich: 'on', vim: 'on'});
    await t.go('/workflows/onboarding');
    await waitForEditor(t, 0); await waitForEditor(t, 1);
    if (again) {
      await t.click(switchBtn('Editor', 0));
      await t.until(`!${mounted(0)}`, 'editor 1 off');
      await t.click(switchBtn('Editor', 0));
      await t.until(mounted(0), 'editor 1 on again');
    }
    const word = again ? 'Zeta' : 'Alpha';
    const [first0, second0] = [await t.js(`${textareaOf(0)}.value`), await t.js(`${textareaOf(1)}.value`)];
    await focusEditor(t, 0); await t.type(` ${word}1`);
    await focusEditor(t, 1, {insert: false});
    await ex(t, ':q');
    await t.until(`${vimPanel(1)}.includes('unsaved')`, ':q in the second editor refuses').catch(() => {});
    const bad = collect();
    const panel = await t.js(vimPanel(1));
    bad.ok(/unsaved changes/.test(panel), `:q in the second field says "unsaved changes" after a change in the first; it says ${j(panel)}`);
    bad.eq(await t.page(), '/workflows/onboarding', 'still on the workflow page');
    await focusEditor(t, 1); await t.type(`${word}2`);
    const before = hasPost(t, '/workflows/onboarding').length;
    await t.submitted(() => ex(t, ':w'), ':w in the second editor');
    const posts = hasPost(t, '/workflows/onboarding').slice(before);
    bad.eq(posts.length, 1, 'POSTs of one :w');
    const form = new URLSearchParams(posts[0]?.body ?? '');
    const descriptions = form.getAll('stage_description');
    bad.eq([descriptions[0]?.replace(` ${word}1`, ''), descriptions[1]?.replace(`${word}2`, '')], [first0, second0], `the POST carries both texts, each as it was with only the typed words added: ${j(descriptions)}`);
    const toml = await readFileOf('editor', 'workflows/onboarding.toml');
    bad.eq(toml.split('\n').filter(l => l.startsWith('description = ')), [form.get('description'), ...descriptions].filter(d => d).map(d => `description = ${j(d)}`), `the stored workflow has exactly the description lines of the POST (the workflow's and the stages'): ${j(form.get('description'))} and ${j(descriptions)}`);
    bad.done();
  });
}

// ---------------------------------------------------------------- what a mount starts in
async function pendingBundle(t, id, {vim = 'on'} = {}) {
  await t.go('/board');
  await setPrefs(t, {rich: 'on', vim, preview: 'off'});
  const rule = await t.hold('/static/editor.js');
  await t.go(`/items/${id}/edit`, 0);
  const held = await t.next('/static/editor.js');
  await t.until(`${switchesOf()} != null`, 'the glue waits for the bundle');
  return {rule, held};
}
await check('mount.typed-while-the-bundle-loads.starts-in-insert-and-continues', async () => {
  const id = take('editor');
  const t = await openTab({origin: origins.editor, width: 1280, label: 'pending typed'});
  const {rule, held} = await pendingBundle(t, id);
  await t.click(textareaOf()); await t.selectAll(); await t.type('Check the queue.');
  await t.pass(held); await t.unhold(rule);
  await t.until(mounted(), 'the editor mounted');
  await modeKnown(t);
  const bad = collect();
  bad.ok(!(await t.js(inNormal())), 'the editor starts in Insert mode after text was typed while it loaded');
  await t.type(' Next word');
  bad.eq(await t.js(`${textareaOf()}.value`), 'Check the queue. Next word', 'the text typed before and after the mount');
  await t.submitted(() => t.click(saveOf(itemForm)), 'Save', 200);
  bad.eq(await poolBody('editor', id), 'Check the queue. Next word', 'the stored body');
  bad.done();
});
await check('mount.only-clicked.starts-in-normal', async () => {
  const id = take('editor');
  const t = await openTab({origin: origins.editor, width: 1280, label: 'pending clicked'});
  const {rule, held} = await pendingBundle(t, id);
  await t.click(textareaOf());
  await t.pass(held); await t.unhold(rule);
  await t.until(mounted(), 'the editor mounted');
  await modeKnown(t);
  assert.ok(await t.js(inNormal()), 'a textarea that was only clicked starts in Normal mode');
});
await check('mount.vim-switch-later.starts-in-normal', async () => {
  const id = take('editor');
  const t = await openTab({origin: origins.editor, width: 1280, label: 'vim later'});
  await t.go('/board');
  await setPrefs(t, {rich: 'on', vim: 'off', preview: 'off'});
  await t.go(`/items/${id}/edit`);
  await waitForEditor(t);
  await focusEditor(t);
  await t.type('x');
  await t.click(switchBtn('Vim'));
  await t.until(`${switchBtn('Vim')}.getAttribute('aria-pressed') === 'true'`);
  await t.until(inNormal(), 'vim turned on later starts in Normal mode');
});
await check('mount.late-glue.keys-typed-before-it-runs-are-stored-as-typed', async () => {
  const id = take('editor');
  const t = await openTab({origin: origins.editor, width: 1280, label: 'late glue'});
  await t.go('/board');
  await setPrefs(t, {rich: 'on', vim: 'on', preview: 'off'});
  const rule = await t.hold('/static/editor-glue.js');
  await t.go(`/items/${id}/edit`, 0);
  const held = await t.next('/static/editor-glue.js');
  await t.until(`${textareaOf()} != null`);
  await t.click(textareaOf()); await t.selectAll(); await t.type('Check the queue.');
  await t.pass(held); await t.unhold(rule);
  await waitForEditor(t);
  await t.type(' Next word');
  await t.submitted(() => t.click(saveOf(itemForm)), 'Save', 200);
  assert.equal(await poolBody('editor', id), 'Check the queue. Next word', 'the stored body (the keys typed after the glue ran continue as text)');
});

// ---------------------------------------------------------------- a note that holds a NUL
for (const [width, touch] of [[1280, false], [390, true]]) {
  await check(`preview.stage-note-with-nul.${width}px.${variant(touch)}`, async () => {
    const t = await openTab({origin: origins.preview, width, touch, label: 'nul'});
    await t.go('/board');
    await setPrefs(t, {rich: 'on', vim: 'off', preview: 'on'});
    await t.go(`/items/${T1}/stages/s20002/text`);
    await waitForEditor(t);
    if (width < 900) await t.click(paneBtn('Read'));
    await t.until(`${q('[data-editor-preview]')}?.textContent.trim().length > 0 && !${q('[data-editor-preview]')}.hidden`, 'the preview shows the note');
    const bad = collect();
    const text = await t.js(`${q('[data-editor-preview]')}.textContent`);
    bad.eq(text.trim(), 'Before\uFFFDafter', "the preview shows the NUL's replacement character and nothing else");
    bad.ok(!text.includes('\\0'), 'the preview does not show the two characters \\0');
    bad.eq(await t.js(`${textareaOf()}.value`), 'Before\\0after', 'the editor shows the NUL as \\0');
    const post = t.requests.filter(r => r.method === 'POST' && r.path.startsWith('/preview')).at(-1);
    bad.ok(new URLSearchParams(post?.body ?? '').get('escaped_body') === 'true', `the preview request carries escaped_body=true: ${post?.body?.slice(0, 80)}`);
    bad.done();
  });
}

// ================================================================ the live preview
const previewPosts = t => t.requests.filter(r => r.method === 'POST' && r.path.startsWith('/preview'));
const previewBox = q('[data-editor-preview]');
const previewText = t => t.js(`${previewBox}?.textContent ?? ''`);
async function previewPage(t, {rich = 'on', vim = 'off', preview = 'on', path = `/items/${N2}/edit`} = {}) {
  await t.go('/board');
  await setPrefs(t, {rich, vim, preview});
  await t.go(path);
  await t.until(`${switchesOf()} != null`, 'the glue added the switches');
  if (rich === 'on') await t.until(mounted(), 'the editor mounted');
  await t.frames();
}
const writeSurface = i => `(${mounted(i)} ? ${cmScroller(i)} : ${textareaOf(i)})`;

for (const [width, touch] of [[1280, false], [390, true]]) {
  await check(`preview.request-on-open-and-after-typing.${width}px.${variant(touch)}`, async () => {
    const t = await openTab({origin: origins.preview, width, touch, label: 'preview requests'});
    await previewPage(t);
    await eventually(() => previewPosts(t).length >= 1, 'a preview request when the page opens');
    const opened = previewPosts(t).length;
    const first = previewPosts(t)[0];
    const bad = collect();
    bad.eq(first.path, `/preview?item=${N2}`, 'the preview URL is the textarea\'s data-preview');
    bad.ok(new URLSearchParams(first.body ?? '').has('csrf') && new URLSearchParams(first.body ?? '').has('body'), `the request carries csrf and body: ${first.body?.slice(0, 60)}`);
    bad.ok(!new URLSearchParams(first.body ?? '').has('escaped_body'), 'no escaped_body for an item body');
    await focusEditor(t); await t.selectAll();
    await t.type('Plain typed-marker-word');
    await eventually(() => previewPosts(t).slice(opened).some(r => new URLSearchParams(r.body ?? '').get('body')?.includes('typed-marker-word')), 'a request after typing');
    if (width < 900) await t.click(paneBtn('Read'));
    await t.until(`${previewBox}.textContent.includes('typed-marker-word')`, 'the answer shows in the preview').catch(async e => { throw Error(`${e.message}: posts ${j(previewPosts(t).map(r => r.body?.slice(0, 200)))}; preview ${j((await previewText(t)).slice(0, 200))}; hidden ${await t.js(`${previewBox}.hidden`)}; problems ${j(t.problems)}`); });
    bad.ok(!(await t.js(`${previewBox}.hidden`)), 'the preview region is shown');
    bad.done();
  });
}
await check('preview.none-with-the-preview-off', async () => {
  const t = await openTab({origin: origins.preview, width: 1280, label: 'preview off'});
  await previewPage(t, {preview: 'off'});
  await focusEditor(t); await t.selectAll();
  await t.type('Plain nothing-should-be-posted');
  // Absence needs a bound: the debounce is 250 ms, so 1 s is four times that. Nothing happens when the preview is off, so there is
  // no event to wait on instead.
  await delay(1000);
  const bad = collect();
  bad.eq(previewPosts(t).length, 0, 'preview requests with the preview off');
  bad.ok(await t.js(`${previewBox}.hidden`), 'the preview region is hidden');
  // Turning it on posts the current text, once.
  await t.click(switchBtn('Preview'));
  await eventually(() => previewPosts(t).length >= 1, 'a request when the preview is turned on');
  await t.until(`${previewBox}.textContent.includes('nothing-should-be-posted')`);
  bad.done();
});
await check('preview.late-answer-is-dropped', async () => {
  const t = await openTab({origin: origins.preview, width: 1280, label: 'late answer'});
  await previewPage(t);
  await eventually(() => previewPosts(t).length >= 1, 'the first request');
  const rule = await t.hold('/preview*', 'Response');
  await focusEditor(t); await t.selectAll();
  await t.type('Plain first-version');
  const one = await t.next('/preview');
  await t.type(' second-version');
  const two = await t.next('/preview');
  await t.pass(two).catch(() => {});
  await t.until(`${previewBox}.textContent.includes('second-version')`, 'the answer to the last request shows');
  await t.pass(one).catch(() => {});
  await t.unhold(rule);
  await t.frames();
  const bad = collect();
  const text = await previewText(t);
  bad.eq(text.trim(), 'Plain first-version second-version', 'the preview still shows the last version, exactly');
  bad.ok(!(text.includes('first-version') && !text.includes('second-version')), 'the late answer replaced the preview');
  // A request answered after the switch is turned off is dropped too.
  const rule2 = await t.hold('/preview*', 'Response');
  await t.type(' third-version');
  const three = await t.next('/preview');
  await t.click(switchBtn('Preview'));
  await t.until(`${switchBtn('Preview')}.getAttribute('aria-pressed') === 'false'`);
  await t.pass(three).catch(() => {});
  await t.unhold(rule2);
  await t.frames();
  bad.ok(await t.js(`${previewBox}.hidden`), 'the region is hidden with the preview off');
  bad.eq((await previewText(t)).trim(), 'Plain first-version second-version', 'an answer that came after the switch was turned off shows: the preview text is still the second version, exactly');
  bad.done();
});
await check('preview.failed-request-keeps-the-last-and-says-so', async () => {
  const t = await openTab({origin: origins.preview, width: 1280, label: 'failed preview'});
  await previewPage(t);
  await t.until(`${previewBox}.textContent.trim().length > 0`, 'the first preview');
  const before = await previewText(t);
  const rule = await t.hold('/preview*');
  await focusEditor(t); await t.selectAll();
  await t.type('Plain will-fail');
  await t.failRequest(await t.next('/preview'));
  await t.unhold(rule);
  await t.until(`(${previewBox}.parentElement.querySelector('[role=status]')?.textContent ?? '').includes('Preview not updated')`, 'the status "Preview not updated"');
  assert.equal(await previewText(t), before, 'the last preview stays');
});

// scroll in proportion
const longText = Array.from({length: 400}, (_, i) => `Line ${i + 1} of the long text`).join('\n\n');
const fraction = el => `(() => { const e = ${el}; return e.scrollTop / Math.max(1, e.scrollHeight - e.clientHeight); })()`;
async function fill(t) {
  await focusEditor(t); await t.selectAll(); await t.insert(longText);
  await t.until(`${previewBox}.textContent.includes('Line 400')`, 'the long text is previewed');
  await t.frames();
}
for (const scheme of SCHEMES) {
  await check(`preview.scroll-in-proportion.desktop.${scheme}`, async () => {
    const t = await openTab({origin: origins.preview, width: 1280, scheme, label: 'scroll desktop'});
    await previewPage(t);
    await fill(t);
    await t.key('ArrowUp', {mods: COMMAND, commands: ['moveToBeginningOfDocument']});
    await t.until(`${fraction(writeSurface(0))} < 0.01`, 'the text is at its top');
    const box = await t.rect(writeSurface(0));
    assert.ok(await t.js(`${writeSurface(0)}.scrollHeight > ${writeSurface(0)}.clientHeight + 50`), 'the text scrolls in the editor');
    const bad = collect();
    for (const dy of [900, 700, -500]) {
      await t.scroll(box.x + box.w / 2, box.y + box.h / 2, dy);
      await t.frames();
      const w = await t.js(fraction(writeSurface(0))), p = await t.js(fraction(previewBox));
      bad.ok(Math.abs(w - p) <= 0.02, `after a wheel of ${dy}: the text is at ${w.toFixed(3)}, the preview at ${p.toFixed(3)}`);
    }
    bad.done();
  });
}
for (const [rich, touch] of [['off', true], ['on', true], ['off', false]]) {
  await check(`preview.scroll-opens-at-the-same-proportion.320px.${variant(touch)}.editor-${rich}`, async () => {
    const t = await openTab({origin: origins.preview, width: 320, touch, label: 'scroll phone'});
    await previewPage(t, {rich});
    await focusEditor(t); await t.selectAll(); await t.insert(longText);
    await t.until(`${previewBox}.textContent.includes('Line 400')`, 'previewed');
    await t.key('ArrowUp', {mods: COMMAND, commands: ['moveToBeginningOfDocument']});
    await t.until(`${fraction(writeSurface(0))} < 0.01`, 'the text is at its top');
    const box = await t.rect(writeSurface(0));
    const range = await t.js(`${writeSurface(0)}.scrollHeight - ${writeSurface(0)}.clientHeight`);
    await t.scroll(box.x + box.w / 2, box.y + Math.min(box.h / 2, 200), Math.round(range * 0.72));
    const w = await t.js(fraction(writeSurface(0)));
    const bad = collect();
    bad.ok(w > 0.2 && w < 0.98, `the gesture scrolled the text to a useful position (${w.toFixed(3)})`);
    await t.click(paneBtn('Read'));
    await t.until(`${previewBox}.checkVisibility()`, 'the Preview pane opens');
    await t.frames();
    const p = await t.js(fraction(previewBox));
    bad.ok(Math.abs(w - p) <= 0.02, `the text was at ${w.toFixed(3)}; the preview opened at ${p.toFixed(3)}`);
    bad.done();
  });
}

// the plain Preview button without JavaScript
await check('preview.plain-button-without-javascript', async () => {
  const t = await openTab({origin: origins.preview, width: 390, touch: true, script: false, label: 'plain preview'});
  await t.go(`/items/${N2}/edit`);
  // v1.3: the editor page's bar holds an empty "Editor settings" group for the glue's switches; no glue fills it.
  assert.equal(await t.js(`${q('form[data-draft]')}.querySelectorAll('[role=group][aria-label="Editor settings"] button, [role=group][aria-label="Editor pane"]').length`), 0, 'no glue ran');
  const hashBefore = await t.js(`${q('form[data-draft] input[name=hash]')}.value`);
  await t.click(textareaOf()); await t.selectAll(); await t.type('**Bold** and <script>alert(1)</script> *draft*');
  await t.submitted(() => t.click(`${qa('form[data-draft] button')}.find(b => b.value === 'preview')`), 'the Preview button', 200);
  const bad = collect();
  const html = await t.js(`document.querySelector('main').innerHTML`);
  bad.ok(/<strong>Bold<\/strong>/.test(html), 'the preview renders the Markdown');
  bad.ok(await t.js(`!document.querySelector('main script')`), 'raw HTML in the text is not live markup in the preview');
  bad.eq(await t.js(`${textareaOf()}.value`), '**Bold** and <script>alert(1)</script> *draft*', 'the typed text is in the textarea again');
  bad.eq(await t.js(`${q('form[data-draft] input[name=hash]')}.value`), hashBefore, 'the form keeps the version it showed');
  bad.ok(await t.js(`!!${qa('form[data-draft] button')}.find(b => b.textContent.trim() === 'Save')`), 'Save is still there');
  bad.done();
});

// ================================================================ token colours, editor against preview
const tokenDoc = '# Heading\n\n```rust\n// a comment\nfn main() {\n    let s = "text";\n    let n = 42;\n}\n```\n';
for (const scheme of SCHEMES) {
  await check(`tokens.editor-equals-preview.${scheme}`, async () => {
    const t = await openTab({origin: origins.preview, width: 1280, scheme, label: 'tokens'});
    await previewPage(t);
    await focusEditor(t); await t.selectAll(); await t.insert(tokenDoc);
    await t.until(`${previewBox}.querySelector('pre code') && ${previewBox}.textContent.includes('fn')`, 'the fence is previewed');
    await t.frames();
    const colours = await t.js(`(() => {
      const root = ${cmRoot()}, box = ${previewBox};
      const inEditor = text => { const s = [...root.querySelectorAll('.cm-line span, .cm-line')].filter(e => (e.textContent === text || (text === 'Heading' && e.textContent.endsWith('Heading'))) && !e.querySelector('span')).pop(); return s && getComputedStyle(s).color; };
      const inPreview = (sel, text) => { const s = [...box.querySelectorAll(sel)].find(e => e.textContent === text && !e.querySelector('span')) ; return s && getComputedStyle(s).color; };
      return {keyword: [inEditor('fn'), inPreview('pre code span', 'fn')],
        string: [inEditor('"text"'), inPreview('pre code span', '"text"')],
        comment: [inEditor('// a comment'), inPreview('pre code span', '// a comment')],
        number: [inEditor('42'), inPreview('pre code span', '42')],
        heading: [inEditor('Heading'), inPreview('h1', 'Heading')]};
    })()`);
    const bad = collect();
    for (const [kind, [e, p]] of Object.entries(colours)) {
      bad.ok(e && p && e === p, `${kind}: the editor has ${e}, the preview ${p}`);
    }
    await t.shot(`tokens-${scheme}`);
    bad.done();
  });
}

// ================================================================ the board
const card = id => q(`[data-card="${id}"]`);
const body = column => q(`[data-column="${column}"]`);
const closedHalf = column => q(`details[data-closed="${column}"]`);
const columnOf = (t, id) => t.js(`${card(id)}?.closest('[data-column]')?.dataset.column ?? (${card(id)}?.closest('details[data-closed]')?.dataset.closed ?? null)`);
const closedColumnOf = (t, id) => t.js(`${card(id)}?.closest('details[data-closed]')?.dataset.closed ?? null`);
const order = (t, column) => t.js(`${qa(`[data-column="${column}"] > [data-card]`)}.map(c => c.dataset.card)`);
const cardPoint = async (t, id, fy = 0) => {
  await t.reveal(card(id));
  return t.js(`(() => { const r = ${card(id)}.getBoundingClientRect(); return {x: r.x + 8, y: r.y + 8 + ${fy} * r.height}; })()`);
};
async function boardTab(t) {
  await t.go('/board');
  await t.until(`${q('[data-live=board]')} != null && ${qa('[data-card]')}.length > 0`, 'the board');
}
const cardPosts = t => t.requests.filter(r => r.method === 'POST' && /^\/items\/[^/]+\/card$/.test(r.path));
const undoButton = `${qa('[data-move-message] button')}.find(b => /undo/i.test(b.textContent))`;

const endOf = (t, column) => t.js(`(() => { const cards = ${qa(`[data-column="${column}"] > [data-card]`)}; const last = cards.at(-1).getBoundingClientRect(); return {x: last.x + last.width / 2, y: last.bottom - 6}; })()`);
const topOf = (t, id) => t.js(`(() => { const r = ${card(id)}.getBoundingClientRect(); return {x: r.x + r.width / 2, y: r.y + 6}; })()`);
const settle = (t, fn, what) => eventually(fn, what, 6000).catch(() => false);

for (const width of [1280, 768]) {
  await check(`board.drag-across-columns-and-within-a-column.${width}px`, async () => {
    const t = await openTab({origin: origins.board, width, label: 'drag'});
    await boardTab(t);
    const bad = collect();
    const start = await order(t, 'doing');
    bad.ok(start.includes(T3) && start.includes(T1), `the fixture has T1 and T3 in "doing": ${j(start)}`);
    const home = await columnOf(t, T2);
    const away = home === 'doing' ? 'blocked' : 'doing';
    // Across columns: T2 to the end of another column; Undo puts it back; then the drop again. Below 900 px the columns are
    // stacked (§10.2 Board "Compact"): T2 is put at the top of the window, and when the end of the other column is still out of
    // view the drop goes to the top of that column (a drop outside the window reaches no column).
    const across = async () => {
      await t.reveal(body(away));
      const from = await cardPoint(t, T2);
      if (width < 900) {
        await t.js(`${card(T2)}.scrollIntoView({block: 'start', behavior: 'instant'})`);
        await t.frames();
        Object.assign(from, await t.js(`(() => { const r = ${card(T2)}.getBoundingClientRect(); return {x: r.x + 8, y: r.y + 8}; })()`));
      }
      let to = await endOf(t, away);
      if (to.y > t.height - 8) to = await t.js(`(() => { const r = ${body(away)}.getBoundingClientRect(); return {x: r.x + r.width / 2, y: r.y + 4}; })()`);
      assert.ok(to.y > 0 && to.y < t.height, `the column ${away} is in view for the drop (${j(to)})`);
      await t.drag(from, to);
    };
    await across();
    await settle(t, async () => (await columnOf(t, T2)) === away, `T2 in ${away}`);
    bad.eq(await columnOf(t, T2), away, 'T2 after the drop');
    bad.eq(cardPosts(t).at(-1)?.path, `/items/${T2}/card`, 'the drop posts to the card form action');
    await settle(t, () => t.js(`!!${undoButton}`), 'an Undo button in the message');
    bad.ok(await t.js(`!!${undoButton}`), 'the message offers Undo');
    if (await t.js(`!!${undoButton}`)) {
      await t.click(undoButton);
      await settle(t, async () => (await columnOf(t, T2)) === home, `T2 back in ${home}`);
    }
    bad.eq(await columnOf(t, T2), home, 'T2 after Undo');
    await boardTab(t);
    bad.eq(await columnOf(t, T2), home, 'T2 after Undo and a reload');
    await across();
    await settle(t, async () => (await columnOf(t, T2)) === away, `T2 in ${away} again`);
    await boardTab(t);
    bad.eq(await columnOf(t, T2), away, 'T2 after the second drop and a reload');
    // Within a column: the last card of "doing" to the top.
    const o = await order(t, 'doing');
    const mover = o.at(-1);
    await t.reveal(card(o[0]));
    await t.drag(await cardPoint(t, mover), await topOf(t, o[0]));
    await settle(t, async () => (await order(t, 'doing'))[0] === mover, 'the card is first');
    bad.eq((await order(t, 'doing'))[0], mover, `the card dragged to the top of its column (before: ${j(o)})`);
    await boardTab(t);
    bad.eq(await order(t, 'doing'), [mover, ...o.slice(0, -1)], 'the order after a reload');
    bad.done();
  });
}

// "Move to" by form, with and without JavaScript, by mouse and by touch
const moveTo = async (t, id, column) => {
  await t.reveal(card(id));
  await t.click(`${card(id)}.querySelector('details[data-protect-open] > summary')`);
  await t.until(`${card(id)}.querySelector('details[data-protect-open]').open`, 'Move to opened').catch(async e => { throw Error(`${e.message}: ${j(await t.js(`(() => { const c = ${card(id)}; const s = c.querySelector('details[data-protect-open] > summary'); const r = s.getBoundingClientRect(); return {col: c.closest('[data-column]')?.dataset.column, closedHalf: c.closest('details[data-closed]')?.open, rect: [r.x, r.y, r.width, r.height], scroll: scrollY, hash: c.dataset.hash}; })()`))}`); });
  await t.click(`${qa(`[data-card="${id}"] form[data-card-form] button`)}.find(b => b.name === 'column' && b.value === ${j(column)})`);
};
// `moveTo` returns at the click, and the card's form posts natively also with a script (board.js takes only the toast's Undo).
// A navigation or the end of a check that follows at once supersedes that POST, and the move is then not stored (5 of 5 in
// target/wp142red/diag-r3.log). A setup or cleanup move therefore waits for the answer's page and checks that it shows the card
// in `column`.
const moveLanded = async (t, id, column, what) => {
  await t.submitted(() => moveTo(t, id, column), what, 200);
  const now = await columnOf(t, id);
  assert.equal(now, column, `${what}: the answer shows the card in ${j(now)}`);
};
// Puts a card back where the check found it. A cleanup that fails prints a NOTE (the check's result stands), so that the next check
// does not start from a wrong board in silence.
async function putBack(t, id, column, cell) {
  try {
    await boardTab(t);
    if ((await columnOf(t, id)) !== column) await moveLanded(t, id, column, `put ${id} back in ${column}`);
  } catch (e) {
    console.log(`NOTE cleanup failed in ${cell}: ${String(e.message ?? e).split('\n')[0]}`);
  }
}
for (const [width, touch] of [[1280, false], [390, true]]) for (const script of [false, true]) {
  await check(`board.move-to.${script ? 'with' : 'without'}-javascript.${width}px.${variant(touch)}`, async () => {
    const t = await openTab({origin: origins.board, width, touch, script, label: 'move to'});
    await boardTab(t);
    const bad = collect();
    const home = await columnOf(t, T4);
    const away = home === 'done' ? 'blocked' : 'done';
    if (script) await moveTo(t, T4, away);
    else await t.submitted(() => moveTo(t, T4, away), 'Move to', 200);
    await settle(t, async () => (await columnOf(t, T4)) === away, `T4 in ${away}`);
    bad.eq(await columnOf(t, T4), away, `T4 after "Move to ${away}"`);
    const message = await t.js(`${q('[data-move-message]')}?.textContent.trim() ?? ''`);
    bad.ok(/moved/i.test(message) && /undo/i.test(message), `the message says what moved and offers Undo: ${j(message)}`);
    if (!script) {
      const url = await t.page();
      bad.ok(/moved=/.test(url) && /hash=/.test(url) && /from=/.test(url) && /was=/.test(url), `the redirect carries moved, hash, from and was: ${url}`);
    }
    if (await t.js(`!!${undoButton}`)) {
      if (script) await t.click(undoButton);
      else await t.submitted(() => t.click(undoButton), 'Undo', 200);
      await settle(t, async () => (await columnOf(t, T4)) === home, `T4 back in ${home}`);
    }
    bad.eq(await columnOf(t, T4), home, 'T4 after Undo');
    bad.done();
  });
}
await check('board.closed-halves.start-folded-without-javascript', async () => {
  const t = await openTab({origin: origins.board, width: 1280, script: false, label: 'folded'});
  await t.go('/board');
  const open = await t.js(`${qa('details[data-closed]')}.filter(d => d.open).length`);
  assert.equal(open, 0, 'closed halves open on a load without JavaScript');
});
await check('board.closed-half-opened-stays-open-after-refresh-and-reload', async () => {
  const a = await openTab({origin: origins.board, width: 1280, label: 'closed A'});
  await boardTab(a);
  const bad = collect();
  const column = await a.js(`${qa('details[data-closed]')}[0].dataset.closed`);
  const half = closedHalf(column);
  bad.ok(await a.js(`!${half}.open`), 'the closed half starts folded');
  await a.click(`${half}.querySelector('summary')`);
  await a.until(`${half}.open`, 'the closed half opened by click');
  // Another writer moves a card by the page: this tab refreshes live.
  const b = await openTab({origin: origins.board, width: 1280, label: 'closed B'});
  await boardTab(b);
  const home = await columnOf(b, T4);
  const away = home === 'done' ? 'blocked' : 'done';
  await moveTo(b, T4, away);
  await a.until(`${card(T4)}?.closest('[data-column]')?.dataset.column === ${j(away)}`, 'the refresh moved T4 in the first tab');
  bad.ok(await a.js(`${closedHalf(column)}?.open`), 'the closed half stays open after a live refresh');
  await boardTab(a);
  bad.ok(await a.js(`${closedHalf(column)}?.open`), 'the closed half stays open after a reload of the same tab');
  const stored = await a.js(`sessionStorage.getItem('noted.board.closed')`);
  bad.eq(stored, JSON.stringify([column]), 'sessionStorage "noted.board.closed" is the list of the one column opened in this tab');
  // A new tab does not share it.
  const c = await openTab({origin: origins.board, width: 1280, label: 'closed C'});
  await boardTab(c);
  bad.ok(await c.js(`!${closedHalf(column)}.open`), 'a new tab starts folded');
  // Put T4 back.
  await putBack(b, T4, home, 'board.closed-half-opened-stays-open-after-refresh-and-reload');
  bad.done();
});
await check('board.dragged-closed-card-shows-in-the-targets-closed-half', async () => {
  const t = await openTab({origin: origins.board, width: 1280, label: 'closed drag'});
  await boardTab(t);
  const bad = collect();
  const info = await t.js(`(() => { const d = ${qa('details[data-closed] [data-card]')}[0]; return d && {id: d.dataset.card, column: d.closest('details[data-closed]').dataset.closed}; })()`);
  bad.ok(info, 'the fixture has a closed card');
  if (!info) return bad.done();
  const target = ['todo', 'doing', 'blocked', 'done'].find(c => c !== info.column && c !== 'doing');
  await t.click(`${closedHalf(info.column)}.querySelector('summary')`);
  await t.until(`${closedHalf(info.column)}.open`);
  await t.reveal(body(target));
  const to = await t.js(`(() => { const r = ${body(target)}.getBoundingClientRect(); return {x: r.x + r.width / 2, y: r.y + Math.min(r.height / 2, 30)}; })()`);
  await t.drag(await cardPoint(t, info.id), to);
  await settle(t, async () => (await closedColumnOf(t, info.id)) === target, `${info.id} in the closed half of ${target}`);
  bad.eq(await closedColumnOf(t, info.id), target, `the dragged closed card (from "${info.column}") in the closed half of "${target}"`);
  await boardTab(t);
  bad.eq(await closedColumnOf(t, info.id), target, 'in the closed half of the target after a reload');
  bad.done();
});
await check('board.touch-has-no-drag.move-to-is-the-way', async () => {
  const t = await openTab({origin: origins.board, width: 390, touch: true, label: 'touch board'});
  await boardTab(t);
  const draggable = await t.js(`${qa('[data-card]')}.filter(c => c.draggable || c.querySelector('[draggable=true]')).length`);
  assert.equal(draggable, 0, 'cards are draggable with a coarse pointer');
});
// With a "Move to" form open, the page holds a draft: the live refresh is declined with "changed elsewhere" and the board is NOT replaced
// (measured 4 of 4 runs and by `core.js`: `holdsDraft(main)` is true), so the form still carries the version it was opened with and
// its submit is refused with a 409. The outcome "the live update replaced the card" cannot be reached while the form is open, and the
// old check's way out for it is dropped; B's move is awaited before A looks, so no other outcome is left to race.
await check('board.move-to-live-update-and-stale-form', async () => {
  const a = await openTab({origin: origins.board, width: 1280, label: 'stale A'});
  const b = await openTab({origin: origins.board, width: 1280, label: 'stale B'});
  await boardTab(a); await boardTab(b);
  const bad = collect();
  const home = await columnOf(a, T4);
  const [first, second] = ['done', 'blocked', 'doing', 'todo'].filter(c => c !== home);
  const CHANGED = 'changed elsewhere — reload to see the current version';
  // A opens the form (a draft: the refresh is declined); B moves the card.
  await a.reveal(card(T4));
  await a.click(`${card(T4)}.querySelector('details[data-protect-open] > summary')`);
  await a.until(`${card(T4)}.querySelector('details[data-protect-open]').open`, 'the Move to form of A is open');
  const hashShown = await a.js(`${card(T4)}.dataset.hash`);
  await moveTo(b, T4, first);
  await eventually(async () => (await columnOf(b, T4)) === first, 'the second tab moved the card (its write is stored)');
  await a.until(`${q('[data-message]')}?.textContent === ${j(CHANGED)}`, 'the live refresh reaches A and is declined with "changed elsewhere"').catch(async e => {
    throw Error(`${e.message}: A shows T4 in ${j(await columnOf(a, T4))} with hash ${j(await a.js(`${card(T4)}?.dataset.hash`))} (it showed ${home}, ${hashShown}), message ${j(await a.js(`${q('[data-message]')}?.textContent ?? null`))}`);
  });
  bad.eq(await a.js(`${card(T4)}?.querySelector('details[data-protect-open]')?.open`), true, 'A keeps its open "Move to" form');
  bad.eq(await columnOf(a, T4), home, 'the board of A was not replaced: T4 is still in the column A showed');
  bad.eq(await a.js(`${card(T4)}.dataset.hash`), hashShown, 'the card of A still carries the version it showed');
  bad.eq(await a.js(`${qa(`[data-card="${T4}"]`)}.length`), 1, 'one card for T4 in A');
  console.log(`NOTE board.move-to-live-update-and-stale-form: outcome "kept Move form, changed elsewhere" (T4 ${home} -> ${first} in B; A shows ${j(CHANGED)}); the replacement outcome is unreachable with the form open`);
  // The kept form submits the version it was opened with: the answer is a 409.
  await a.reveal(card(T4));
  const button = `${qa(`[data-card="${T4}"] form[data-card-form] button`)}.find(x => x.name === 'column' && x.value === ${j(second)})`;
  bad.ok(await a.js(`!!${button}`), `the kept form offers "${second}" (home ${home}, moved to ${first})`);
  await a.submitted(() => a.click(button), 'the stale move');
  bad.eq(await a.status(), 409, 'the answer to the stale Move to' + await a.diagnose(409));
  bad.ok(await a.js(`!!${q('[data-board]')}`), 'the answer shows the board');
  // v1.3 (§10.2 "Undo"): a 409 of a move is said in the toast box, without Undo. (v1.2 checked the error's own words, "changed
  // in the meantime", which the contract does not name.)
  const refusal = await a.js(`${q('[data-move-message] [data-toast]')}?.textContent.trim() ?? ''`);
  bad.ok(/changed/.test(refusal), `the toast of the answer says that the card changed: ${j(refusal)}`);
  bad.ok(await a.js(`!${q('[data-move-message] [data-toast] form')}`), 'the toast of a refusal has no Undo');
  bad.eq(await columnOf(a, T4), first, `the answer shows T4 where B put it (${first})`);
  bad.eq(await a.js(`${qa(`[data-card="${T4}"]`)}.length`), 1, 'one card for T4 in the answer');
  await boardTab(b);
  bad.eq(await columnOf(b, T4), first, 'stored: T4 stays where B put it, not moved to the second column');
  await moveTo(b, T4, home);
  await eventually(async () => (await columnOf(b, T4)) === home, 'T4 is put back');
  bad.done();
});

// ================================================================ the item page
const rowOf = id => q(`[data-stage-row="${id}"]`);
const quickBox = id => `${rowOf(id)}.querySelector('[data-stage-summary] button[role=checkbox]')`;
const optionsOf = id => `${rowOf(id)}.querySelector('[data-stage-controls]')`;
const optionsSummary = id => `${optionsOf(id)}.querySelector(':scope > summary')`;
const renameField = id => `${optionsOf(id)}.querySelector('form input[name=text]')`;
const statusSelect = id => `${optionsOf(id)}.querySelector('form[data-stage-form] select[name=status]')`;
const setStatusButton = id => `${optionsOf(id)}.querySelector('form[data-stage-form] button:not([role])')`;
const buttonIn = (root, name, value) => `[...${root}.querySelectorAll('button')].find(b => b.name === ${j(name)} && b.value === ${j(value)})`;
const messageText = t => t.js(`${q('[data-message]')}?.textContent.trim() ?? ''`);
const ticked = (t, id) => t.js(`${quickBox(id)}?.getAttribute('aria-checked')`);
const trackerLabel = (t, id) => t.js(`${q('[data-tracker]')}?.querySelector('a[href*="stage=${id}"]')?.getAttribute('aria-label') ?? null`);
const revisionOf = (t, root) => t.js(`[...${root}.querySelectorAll('input[name^=revision-]')].map(i => i.name).join(',')`);
const comparison = q('[data-comparison]');
const itemUrl = id => `/items/${id}`;
// What a stale tick that was not refused needs to be understood: the writes tab A sent, and what both tabs show.
async function staleDiagnostic(a, b, id) {
  const posts = a.requests.filter(r => r.method === 'POST' && r.path.startsWith('/items/')).map(r => `${r.path} -> ${r.status ?? 'no answer'}`);
  const gets = a.requests.filter(r => r.method === 'GET' && r.type === 'Fetch' && r.path.startsWith('/items/')).length;
  const active = await a.js(`(() => { const e = document.activeElement; return e ? e.tagName + (e.getAttribute('aria-label') ? ' ' + e.getAttribute('aria-label') : '') : 'none'; })()`).catch(() => '?');
  return `A sent ${j(posts)} and made ${gets} refresh read(s); aria-checked A ${j(await ticked(a, id))}, B ${j(await ticked(b, id))}; focus in A on ${active}; A says ${j(await messageText(a))}; B shows a comparison: ${await b.js(`!!${comparison}`)}`;
}

// Tab B writes the quick checkbox twice, awaiting each (its page shows each value), so that the stored value is what it was.
// The item's times are whole seconds: two writes in the second of the one before them store the same bytes, and then the version
// that tab A shows would not be stale. `leaveVersion` therefore has B write its pair again until the version its page shows is
// not A's (`versionOf(t)` reads it from a form that follows a refresh); if no pair gets there, the scenario cannot be built and
// the check says so.
async function writePair(b, id) {
  const value = await ticked(b, id);
  await tick(b, id);
  await eventually(async () => (await ticked(b, id)) !== value, 'tab B shows its first tick (its write is stored)');
  await tick(b, id);
  await eventually(async () => (await ticked(b, id)) === value, 'tab B shows its second tick, the value from before its first (its write is stored)');
}
async function leaveVersion(b, id, aVersion, versionOf) {
  for (let pair = 0; pair < 10; ++pair) {
    if ((await versionOf(b)) !== aVersion) return;
    await writePair(b, id);
  }
  if ((await versionOf(b)) === aVersion) throw Error(`timeout: ten pairs of writes by tab B left the version of the item that tab A shows (${aVersion}): the stored bytes are the same, so a submission of A's would not be stale`);
}
async function secondWriterRestores(b, id, aVersion, versionOf) {
  await writePair(b, id);
  await leaveVersion(b, id, aVersion, versionOf);
}

async function openStageOptions(t, id) {
  // The entry of next_stage starts open and the others closed; a closed entry is opened by its name.
  if (!(await t.js(`${rowOf(id)}.open`))) {
    await t.click(`${rowOf(id)}.querySelector('[data-stage-summary] strong')`);
    await t.until(`${rowOf(id)}.open`, `the entry of ${id} opened`);
  }
  await t.click(optionsSummary(id));
  await t.until(`${optionsOf(id)}.open`, `Options of ${id} opened`);
}
// The Name field after a draft: what it held, then the typed text at its end (End was pressed).
const draftValues = new Map();
const draftOf = (t, id) => draftValues.get(`${t.targetId}/${id}`);
async function typeDraft(t, id, text) {
  await t.click(renameField(id));
  const original = await t.js(`${renameField(id)}.value`);
  await t.key('End');
  await t.type(text);
  draftValues.set(`${t.targetId}/${id}`, original + text);
  await t.until(`${renameField(id)}.value.endsWith(${j(text)})`, 'the draft is in the Name field');
}
// A checkbox is ticked by a real click or by the keyboard (Space) with the focus reached by Tab.
async function tick(t, id, {keyboard = false} = {}) {
  if (keyboard) { await t.tabTo(quickBox(id)); await t.key(' '); } else await t.click(quickBox(id));
}
// A select takes its value from the keyboard: focus by Tab, then the option's label typed.
async function choose(t, select, label) {
  await t.tabTo(select);
  await t.type(label);
  await t.until(`${select}.selectedOptions[0]?.textContent.trim() === ${j(label)}`, `the option "${label}"`);
}
async function itemTabs(label, {width = 1280, touch = false, script = true} = {}) {
  const a = await openTab({origin: origins.item, width, touch, script, label: `${label} A`});
  const b = await openTab({origin: origins.item, width: 1280, label: `${label} B`});
  return {a, b};
}

for (const [width, touch] of [[1280, false], [390, true]]) {
  await check(`item.options-draft.tick-elsewhere.${width}px.${variant(touch)}`, async () => {
    const {a, b} = await itemTabs('elsewhere', {width, touch});
    await a.go(itemUrl(T1)); await b.go(itemUrl(T1));
    await openStageOptions(a, 's20002');
    await typeDraft(a, 's20002', ' draft-text');
    const hashName = await revisionOf(a, optionsOf('s20002'));
    const before = await ticked(a, 's20001');
    const labelBefore = await trackerLabel(a, 's20001');
    await tick(b, 's20001');
    await eventually(async () => (await ticked(b, 's20001')) !== before, 'tab B shows its own tick');
    const bad = collect();
    await a.until(`${quickBox('s20001')}.getAttribute('aria-checked') !== ${j(before)}`, 'the summary of the ticked stage follows live').catch(() => {});
    bad.ok((await ticked(a, 's20001')) !== before, `the summary's checkbox follows (was ${before}, is ${await ticked(a, 's20001')})`);
    bad.ok((await trackerLabel(a, 's20001')) !== labelBefore, `the tracker follows (was ${labelBefore}, is ${await trackerLabel(a, 's20001')})`);
    bad.ok(await a.js(`${optionsOf('s20002')}.open`), 'the open Options stays open');
    bad.eq(await a.js(`${renameField('s20002')}.value`), draftOf(a, 's20002'), 'the open form keeps its text');
    bad.eq(await revisionOf(a, optionsOf('s20002')), hashName, 'the open form keeps the version it was opened with');
    bad.ok(/changed elsewhere/.test(await messageText(a)), `the status says "changed elsewhere": ${j(await messageText(a))}`);
    // Submitted, the form gets the 409 of its original hash with the typed text.
    await a.submitted(() => a.click(buttonIn(optionsOf('s20002'), 'action', 'rename')), 'Save name', 409);
    bad.eq(await a.js(`${q('form[data-unsaved] input[name=text]')}?.value ?? ''`), draftOf(a, 's20002'), 'the 409 page shows the typed text');
    // Another change elsewhere does not replace this page and the status says so.
    await tick(b, 's20001');
    await a.until(`/changed elsewhere/.test(${q('[data-message]')}?.textContent ?? '')`, 'the 409 page says "changed elsewhere"').catch(() => {});
    bad.ok(await a.js(`!!${q('form[data-unsaved]')}`), 'the 409 page is not replaced');
    bad.eq(await a.js(`${q('form[data-unsaved] input[name=text]')}?.value ?? ''`), draftOf(a, 's20002'), 'the typed text is still shown');
    bad.ok(/changed elsewhere/.test(await messageText(a)), `the 409 page says "changed elsewhere": ${j(await messageText(a))}`);
    bad.done();
  });
}

for (const [width, touch] of [[1280, false], [390, true]]) {
  await check(`item.options-draft.tick-in-this-tab.${width}px.${variant(touch)}`, async () => {
    const t = await openTab({origin: origins.item, width, touch, label: 'acknowledged'});
    await t.go(itemUrl(T1));
    await openStageOptions(t, 's20002');
    await typeDraft(t, 's20002', ' ack-draft');
    const hashName = await revisionOf(t, optionsOf('s20002'));
    const before = await ticked(t, 's20001');
    const labelBefore = await trackerLabel(t, 's20001');
    const other = await t.js(`${statusSelect('s20001')}?.value`);
    await tick(t, 's20001');
    const bad = collect();
    await t.until(`${quickBox('s20001')}.getAttribute('aria-checked') !== ${j(before)}`, 'the ticked checkbox changes');
    const SAVED = 'stage saved — open forms kept their original versions';
    await t.until(`${q('[data-message]')}.textContent === ${j(SAVED)}`, `the message says the stage was saved and the open form kept its version (exact text ${j(SAVED)})`).catch(async e => { throw Error(`${e.message}: the message is ${j(await messageText(t))}`); });
    bad.ok((await trackerLabel(t, 's20001')) !== labelBefore, 'the tracker follows');
    bad.ok((await t.js(`${statusSelect('s20001')}?.value`)) !== other, 'the stage form without a draft follows (its status select)');
    bad.ok(await t.js(`${optionsOf('s20002')}.open`), 'the open form is kept open');
    bad.eq(await t.js(`${renameField('s20002')}.value`), draftOf(t, 's20002'), 'the open form keeps its text');
    bad.eq(await revisionOf(t, optionsOf('s20002')), hashName, 'the open form keeps its original version');
    bad.eq(await messageText(t), SAVED, 'the status says the stage was saved');
    await t.submitted(() => t.click(buttonIn(optionsOf('s20002'), 'action', 'rename')), 'Save name', 409);
    bad.eq(await t.js(`${q('form[data-unsaved] input[name=text]')}?.value ?? ''`), draftOf(t, 's20002'), 'the form, submitted, gets the 409 of its original hash with its text');
    bad.done();
  });
}

await check('item.second-refusal.return-focuses-the-original-control.next-submission-enhanced', async () => {
  const {a, b} = await itemTabs('second refusal');
  await a.go(itemUrl(T1)); await b.go(itemUrl(T1));
  await a.js(`window.__same = 'kept'`);
  await openStageOptions(a, 's20002');
  await choose(a, statusSelect('s20002'), 'Blocked');
  const aVersion = await revisionOf(a, optionsOf('s20002'));
  const tickedBefore = await ticked(a, 's20001');
  await tick(b, 's20001');
  await eventually(async () => (await ticked(b, 's20001')) !== tickedBefore, 'tab B shows its own tick');
  await a.until(`${quickBox('s20001')}.getAttribute('aria-checked') !== ${j(tickedBefore)}`, 'tab A shows the tick made in tab B (the live refresh has reached it)');
  await a.click(setStatusButton('s20002'));
  const bad = collect();
  await a.until(`!!${comparison}`, 'the first refusal opens the comparison');
  bad.ok(await a.js(`document.activeElement === ${comparison}`), 'the comparison has the focus');
  bad.eq(await a.js(`window.__same`), 'kept', 'the refusal did not navigate');
  // A second writer, then Apply: refused again, the same comparison. B's write is stored before Apply is sent (B shows its tick).
  const tickedSecond = await ticked(b, 's20001');
  await tick(b, 's20001');
  await eventually(async () => (await ticked(b, 's20001')) !== tickedSecond, 'tab B shows its second tick (its write is stored)');
  // B has brought the value back to what A's page shows; its stored version must still not be A's (the next submission is refused again).
  await leaveVersion(b, 's20001', aVersion, t => revisionOf(t, optionsOf('s20002')));
  await a.click(`${comparison}.querySelector('form[data-unsaved] button')`);
  await a.until(`/changed|compare/.test(${q('[data-message]')}.textContent) && !${comparison}.hasAttribute('aria-busy')`, 'the second refusal is shown');
  bad.eq(await a.js(`${qa('[data-comparison]')}.length`), 1, 'one comparison after a second refusal');
  // Return: the link back to the open forms.
  const back = `${comparison}.querySelector('a[href^="#stage-"]')`;
  bad.ok(await a.js(`!!${back}`), 'the comparison has a link back to the stage');
  if (await a.js(`!!${back}`)) {
    await a.click(back);
    await a.until(`!${comparison}`, 'the comparison closes');
    bad.ok(await a.js(`document.activeElement === ${setStatusButton('s20002')}`), 'Return focuses the control that opened the comparison (Set status)');
    // Its next submission stays enhanced: no navigation, and the comparison comes again.
    await a.key('Enter');
    await a.until(`!!${comparison}`, 'the next submission stays enhanced and is refused again');
    bad.eq(await a.js(`window.__same`), 'kept', 'the next submission did not navigate');
  }
  bad.done();
});

for (const keyboard of [true, false]) {
  await check(`item.apply.focus-follows-the-quick-checkbox.${keyboard ? 'keyboard' : 'mouse'}`, async () => {
    const {a, b} = await itemTabs('apply focus');
    await a.go(itemUrl(T1)); await b.go(itemUrl(T1));
    await openStageOptions(a, 's20002');
    await typeDraft(a, 's20002', ' sibling');
    const sibling = await revisionOf(a, optionsOf('s20002'));
    const before = await ticked(a, 's20001');
    // A's live refresh is held back, so that A's tick is certainly the stale one: the summary of a stage follows a refresh
    // (`item.options-draft.tick-elsewhere`), and a tick made after that carries the fresh version and is accepted. The refresh
    // is A's answer to the server's "changed" event, which the server sends after it has stored B's write; and B shows its tick.
    // B ticks twice, so the stored value is `before` again (under a newer version) when A's stale tick is refused: A's tick asks
    // for the opposite of `before`, and only an Apply that stores it can bring that value back.
    const rule = await a.hold(itemUrl(T1));
    await secondWriterRestores(b, 's20001', sibling, t => revisionOf(t, optionsOf('s20002')));
    const refresh = await a.next(itemUrl(T1));
    assert.equal(await ticked(a, 's20001'), before, 'tab A still shows the old value while its refresh is held');
    await tick(a, 's20001', {keyboard});
    const bad = collect();
    await a.until(`!!${comparison}`, 'the stale tick is refused with a comparison').catch(async e => { throw Error(`${e.message}: ${await staleDiagnostic(a, b, 's20001')}`); });
    if (refresh) await a.pass(refresh).catch(() => {});
  await release(a, rule);
    const bBeforeApply = await ticked(b, 's20001');
    await a.click(`${comparison}.querySelector('form[data-unsaved] button')`);
    await a.until(`!${comparison}`, 'Apply succeeded and the comparison closed');
    // The panel goes before the refresh that replaces the checkbox: what the checks below read is the page after that refresh.
    await a.until(`${q('[data-message]')}.textContent === 'stage saved — open forms kept their original versions'`, 'the refresh after Apply was rendered').catch(async e => { throw Error(`${e.message}: ${await staleDiagnostic(a, b, 's20001')}`); });
    const active = await a.js(`(() => { const e = document.activeElement; return {box: e === ${quickBox('s20001')}, tag: e.tagName, label: e.getAttribute('aria-label'), message: e === ${q('[data-message]')}}; })()`);
    bad.ok(active.box, `after Apply the focus is on the replaced quick checkbox (the focus is on ${j(active)})`);
    const after = await ticked(a, 's20001');
    // A showed `before` when it ticked, so it asked for the other value; B had stored `before` again, so only Apply can have stored the other value.
    bad.eq(bBeforeApply, before, `tab B showed the value of \`before\` just before Apply (A's stale tick asks for the other one)`);
    bad.eq(after, before === 'true' ? 'false' : 'true', `aria-checked of the quick checkbox after Apply, the page refreshed (it was ${j(before)} when A ticked and in B's tab it is ${j(await ticked(b, 's20001'))})`);
    // B's page follows by its own live refresh, which may still be on its way: wait for it, then assert what B shows.
    await eventually(async () => (await ticked(b, 's20001')) === after, 'tab B shows the value that Apply stored').catch(() => {});
    bad.eq(await ticked(b, 's20001'), after, 'tab B shows the same value (its live refresh has reached it)');
    bad.eq(await revisionOf(a, optionsOf('s20002')), sibling, 'the sibling draft keeps its original hash');
    bad.eq(await a.js(`${renameField('s20002')}.value`), draftOf(a, 's20002'), 'the sibling draft keeps its text');
    bad.done();
  });
}

await check('item.stage-node-opens-its-entry-without-javascript', async () => {
  const t = await openTab({origin: origins.item, width: 390, touch: true, script: false, label: 'node'});
  await t.go(itemUrl(T1));
  const node = `${q('[data-tracker]')}.querySelector('a[href*="stage=s20003"]')`;
  assert.ok(await t.js(`!!${node}`), 'the tracker has a node link for s20003');
  await t.submitted(() => t.click(node), 'the node link');
  const bad = collect();
  bad.ok((await t.page()).includes('stage=s20003'), `the URL names the stage: ${await t.page()}`);
  bad.ok(await t.js(`${rowOf('s20003')}.open`), 'the entry of the stage is open');
  bad.ok(await t.js(`location.hash === '#stage-s20003'`), 'the fragment is the stage entry');
  bad.done();
});

// ---------------------------------------------------------------- links in the tracker
// M11 (§10.2 "Parent tree", D46): the parent is chosen in the Parent row's pop-over, a tree of radios (`data-tree`) whose
// rows are `data-tree-item` (the item's id, `""` for "Top level"), with the line "Chosen" (`data-tree-chosen`) and the
// button `action=to` "Move". `parent` is the id of the wanted parent, `""` for the top level. With `find`, that text is
// typed into the Find field first (WP-161). Returns the number of folds it opened by their summaries.
const parentPop = `${qa('[data-side] details[data-pop]')}.find(d => d.querySelector('[data-tree]'))`;
async function chooseParent(t, id, parent, label, {find} = {}) {
  await t.go(itemUrl(id));
  await t.click(`${parentPop}.querySelector(':scope > summary')`);
  await t.until(`${parentPop}.open`, 'the Parent pop-over opened');
  const tree = `${parentPop}.querySelector('[data-tree]')`;
  const row = `${tree}.querySelector('li[data-tree-item="${parent}"]')`;
  const radio = `${row}.querySelector('input[type=radio][value="${parent}"]')`;
  assert.ok(await t.js(`!!${radio}`), `the parent tree has a row with a radio for ${label} (${parent || 'top level'})`);
  assert.ok(await t.js(`${radio}.closest('label').textContent.includes(${j(label)})`), `the row of ${parent || 'top level'} names ${label}: ${await t.js(`${row}.textContent.trim()`)}`);
  if (find !== undefined) {
    const field = `${parentPop}.querySelector('[data-tree-search]')`;
    await t.click(field);
    await t.type(find);
    await t.until(`${field}.value === ${j(find)}`, `Find holds ${j(find)}`);
    await t.until(`${row}.checkVisibility()`, `Find ${j(find)} shows the row of ${label}`);
  }
  // A row inside a closed branch is reached as a user does: each fold around it is opened by its summary.
  let folds = 0;
  for (let fold = 0; fold < 64; ++fold) {
    const outer = `(() => { let last = null; for (let d = ${row}.parentElement.closest('details'); d && ${tree}.contains(d); d = d.parentElement.closest('details')) if (!d.open) last = d; return last; })()`;
    if (!(await t.js(`!!${outer}`))) break;
    await t.click(`${outer}.querySelector(':scope > summary')`, {left: true});
    ++folds;
  }
  await t.click(`${radio}.closest('label')`);
  await t.until(`${radio}.checked`, `${label} is ticked`);
  const ticked = await t.js(`[...${tree}.querySelectorAll('input[type=radio]:checked')].map(b => b.closest('li[data-tree-item]').getAttribute('data-tree-item'))`);
  assert.deepEqual(ticked, [parent], `the one ticked radio is the row of ${label}`);
  const chosen = `${parentPop}.querySelector('[data-tree-chosen=""]')`;
  const shown = parent ? label : 'Top level';
  await t.until(`${chosen}.textContent.split(' › ').at(-1) === ${j(shown)} && ${chosen}.checkVisibility()`, `the line "Chosen" names ${shown}`)
    .catch(async e => { throw Error(`${e.message}: ${j(await t.js(`${chosen}?.textContent`))}`); });
  await t.submitted(() => t.click(`${parentPop}.querySelector('button[name=action][value=to]')`), 'Move', 200);
  assert.equal(await t.js(`location.pathname`), `/items/${id}`, 'Move goes back to the item page');
  assert.deepEqual(await t.js(`[...${tree}.querySelectorAll('input[type=radio]:checked')].map(b => b.value)`), [parent], `the stored parent is ${label}: the page drawn after Move ticks it`);
  return folds;
}
await check('item.tracker-links.add-follow-remove-elsewhere', async () => {
  const {a, b} = await itemTabs('links');
  await a.go(itemUrl(T5)); await b.go(itemUrl(T5));
  const bad = collect();
  bad.ok(await a.js(`!!${q('[data-tracker]')}`), 'a no-needs todo keeps the data-tracker hook');
  bad.eq(await a.js(`${qa('[data-tracker] a[href^="/items/"]')}.length`), 0, 'no link at first');
  await a.js(`window.__tracker = ${q('[data-tracker]')}; window.__anchor = ${q('#child-items')}`);
  await openStageOptions(a, 's60001');
  await typeDraft(a, 's60001', ' keep');
  const hash = await revisionOf(a, optionsOf('s60001'));
  // Add the only link: another tab makes T4 a child of T5.
  await chooseParent(b, T4, T5, 'Renew the TLS certificate');
  await a.until(`${qa(`[data-tracker] a[href="/items/${T4}"]`)}.length > 0`, 'the tracker gains the child link').catch(() => {});
  bad.eq(await a.js(`${qa(`[data-tracker] a[href="/items/${T4}"]`)}.length`), 2, 'the tracker shows two links to the added child: its node in the graph and its entry in the link list');
  bad.ok(await a.js(`window.__tracker === ${q('[data-tracker]')}`), 'the data-tracker hook survives (the same element)');
  bad.ok(await a.js(`!!${q('#child-items[data-child-items]')}`), 'the children anchor (#child-items on data-child-items) is in the page; the live refresh replaces the element itself, so presence is what is asserted');
  // The linked child's title changes elsewhere: graph and link list follow.
  await b.go(`/items/${T4}/edit`);
  await b.click(q('form[data-draft] input[name=title]'));
  await b.selectAll(); await b.type('Order spare disks (renamed)');
  await b.submitted(() => b.click(`${qa('form[data-draft] button')}.find(x => x.textContent.trim() === 'Save')`), 'Save title', 200);
  await a.until(`${qa('[data-tracker] a[href]')}.some(x => /renamed/.test(x.getAttribute('aria-label') ?? '') || /renamed/.test(x.textContent))`, 'the link names follow the new title').catch(() => {});
  const names = await a.js(`${qa(`[data-tracker] a[href="/items/${T4}"]`)}.map(x => (x.getAttribute('aria-label') ?? '') + '|' + x.textContent.trim())`);
  const linkName = 'Child: Order spare disks (renamed) — Blocked 0/2';
  bad.eq(names, [`${linkName}|${linkName}Child: Order spare disk…Blocked 0/2`, `|${linkName}`], 'the graph node (aria-label, then its title, caption and detail) and the link list entry (no aria-label, then its name) follow the new title');
  bad.eq(await a.js(`${renameField('s60001')}.value`), draftOf(a, 's60001'), 'the draft survives');
  bad.eq(await revisionOf(a, optionsOf('s60001')), hash, 'the original hash survives');
  // Remove the only link: T4 goes back to the root.
  await chooseParent(b, T4, '', 'Top level');
  await a.until(`${qa(`[data-tracker] a[href="/items/${T4}"]`)}.length === 0`, 'the link disappears').catch(() => {});
  bad.eq(await a.js(`${qa(`[data-tracker] a[href="/items/${T4}"]`)}.length`), 0, 'the tracker has no link after the removal');
  bad.ok(await a.js(`window.__tracker === ${q('[data-tracker]')}`), 'the data-tracker hook survives the removal');
  bad.ok(await a.js(`!!${q('#child-items[data-child-items]')}`), 'the children anchor (#child-items on data-child-items) is in the page after the removal; the live refresh replaces the element itself, so presence is what is asserted');
  bad.eq(await a.js(`${renameField('s60001')}.value`), draftOf(a, 's60001'), 'the draft survives the removal');
  // The title goes back.
  await b.go(`/items/${T4}/edit`);
  await b.click(q('form[data-draft] input[name=title]'));
  await b.selectAll(); await b.type('Order spare disks');
  await b.submitted(() => b.click(`${qa('form[data-draft] button')}.find(x => x.textContent.trim() === 'Save')`), 'Save title', 200);
  bad.done();
});

await check('item.links-by-keyboard-without-javascript.320px', async () => {
  // Nine children under T5 give one overflow link; each destination is followed by Tab and Enter.
  const maker = await openTab({origin: origins.item, width: 1280, label: 'maker'});
  for (let i = 1; i <= 9; ++i) {
    await maker.go(`/items/new?parent=${T5}&kind=todo`);
    await maker.click(q('form[data-draft] input[name=title]'));
    await maker.type(`Child todo ${i}`);
    await maker.submitted(() => maker.click(`${qa('form[data-draft] button')}.find(x => x.textContent.trim() === 'Save')`), `create ${i}`, 200);
  }
  const t = await openTab({origin: origins.item, width: 320, touch: true, script: false, label: 'keyboard links'});
  await t.go(itemUrl(T5));
  const bad = collect();
  const links = await t.js(`(() => { const hrefs = e => [...e.querySelectorAll('a[href]')].map(a => a.getAttribute('href')); return {tracker: hrefs(${q('[data-tracker]')}), children: hrefs(${q('[data-child-items]')})}; })()`);
  const overflow = links.tracker.find(h => h === `/items/${T5}#child-items`);
  bad.ok(overflow, `the tracker has the overflow link to #child-items: ${j(links.tracker)}`);
  const child = links.tracker.find(h => /^\/items\/[0-9A-Z]{26}$/.test(h) && h !== itemUrl(T5));
  bad.ok(child, 'the tracker has a link to a child');
  // The overflow destination, by Tab and Enter.
  if (overflow) {
    await t.tabTo(`${q('[data-tracker]')}.querySelector('a[href="${overflow}"]')`);
    await t.key('Enter');
    await t.until(`location.hash === '#child-items'`, 'the overflow link goes to #child-items');
    bad.ok(await t.js(`${q('#child-items')}.getBoundingClientRect().top < innerHeight`), 'the children region is in view after the link');
  }
  // The child link, by Tab and Enter, then the parent link back from the child.
  if (child) {
    await t.go(itemUrl(T5));
    await t.submitted(async () => { await t.tabTo(`${q('[data-tracker]')}.querySelector('a[href="${child}"]')`); await t.key('Enter'); }, 'child link', 200);
    bad.eq(await t.page(), child, 'the child link opens the child');
    const parent = `${q('[data-tracker]')}.querySelector('a[href="${itemUrl(T5)}"]')`;
    bad.ok(await t.js(`!!${parent}`), 'the child page has the parent link in its tracker');
    if (await t.js(`!!${parent}`)) {
      await t.submitted(async () => { await t.tabTo(parent); await t.key('Enter'); }, 'parent link', 200);
      bad.eq(await t.page(), itemUrl(T5), 'the parent link opens the parent');
    }
  }
  bad.done();
});

// ---------------------------------------------------------------- a resource card
await check('resource.card-with-rendered-note-and-a-working-archive-link', async () => {
  const t = await openTab({origin: origins.basic, width: 390, touch: true, label: 'resource'});
  await t.go(`/items/01M9SY6DNVZS8JAG15ZS5YMNRZ`);
  const card = q('#resource-r8c1dn');
  const bad = collect();
  bad.ok(await t.js(`!!${card}`), 'the resource card #resource-r8c1dn exists');
  // v1.3 (§10.2 "Resources"): the card names the link and its row of buttons starts with "Open", the address in a new tab
  // with `rel="noopener noreferrer"` (v1.2 made the title the link).
  bad.ok(await t.js(`${card}?.textContent.includes('sacctmgr') ?? false`), 'the card names the link');
  const open = await t.js(`(() => { const a = [...(${card}?.querySelectorAll('a[href]') ?? [])].find(x => x.textContent.trim() === 'Open'); return a ? {href: a.getAttribute('href'), rel: a.rel, target: a.target} : null; })()`);
  bad.ok(open?.href?.startsWith('https://slurm.schedmd.com'), `"Open" links to the URL: ${j(open)}`);
  bad.ok(/noopener/.test(open?.rel ?? '') && /noreferrer/.test(open?.rel ?? '') && open?.target === '_blank', `"Open" opens a new tab without opener or referrer: ${j(open)}`);
  const archive = `${card}?.querySelector('a[href^="/blobs/"]')`;
  bad.ok(await t.js(`!!${archive}`), 'the card offers the archived copy');
  if (await t.js(`!!${archive}`)) {
    const href = await t.js(`${archive}.getAttribute('href')`);
    bad.eq(href, '/blobs/4c3a0d1273d48bc09510b822cd326ac1a29604d65beb72f5d29b1b8727f62a78', 'the archive link names the blob');
    await t.submitted(() => t.click(archive), 'archive link');
    bad.eq(await t.page(), href, 'the link opens the local blob');
    bad.eq(await t.status(), 200, 'the blob answers 200' + await t.diagnose(200));
    bad.ok((await t.js(`document.body.innerText.length`)) > 0, 'the blob has content');
  }
  bad.done();
});
await check('resource.card-note-is-rendered-markdown', async () => {
  const t = await openTab({origin: origins.item, width: 1280, label: 'resource note'});
  await t.go(itemUrl(T1));
  const card = q('[id^="resource-"]');
  const bad = collect();
  bad.ok(await t.js(`!!${card}`), 'T1 has a resource card');
  const note = await t.js(`(() => { const c = ${card}; return {text: c?.innerText ?? '', raw: /[*_\\x60]{1,2}\\w+[*_\\x60]{1,2}/.test(c?.innerText ?? ''), elements: c ? [...c.querySelectorAll('p, em, strong, code, li')].length : 0}; })()`);
  bad.ok(note.elements > 0, `the note is rendered as elements: ${j(note.text.slice(0, 120))}`);
  bad.ok(!note.raw, `the note shows no raw Markdown marks: ${j(note.text.slice(0, 120))}`);
  bad.done();
});

// ================================================================ what a mount and a return must keep
for (const [touch, size] of [[false, 14], [true, 16]]) {
  await check(`editor.font-size.${size}px-where-the-pointer-is-${touch ? 'coarse' : 'fine'}`, async () => {
    const id = take('editor');
    const t = await openTab({origin: origins.editor, width: touch ? 390 : 1280, touch, label: 'font'});
    await t.go('/board');
    await setPrefs(t, {rich: 'on', vim: 'off', preview: 'off'});
    await t.go(`/items/${id}/edit`);
    await waitForEditor(t);
    const sizes = await t.js(`(() => { const c = ${cmContent()}; const l = c.querySelector('.cm-line'); return {content: getComputedStyle(c).fontSize, line: l && getComputedStyle(l).fontSize, family: getComputedStyle(c).fontFamily}; })()`);
    const bad = collect();
    bad.eq(sizes.content, `${size}px`, 'the editor font size');
    bad.ok(/mono/i.test(sizes.family) || /Menlo|Consolas|Courier|SF/i.test(sizes.family), `a monospace font: ${sizes.family}`);
    bad.done();
  });
}

for (const [width, touch] of [[1280, false], [390, true]]) await check(`mount.page-scroll-is-kept-when-editors-mount.${width}px.${variant(touch)}`, async () => {
  const t = await openTab({origin: origins.editor, width, touch, label: 'mount scroll'});
  await t.go('/board');
  await setPrefs(t, {rich: 'on', vim: 'off', preview: 'off'});
  const rule = await t.hold('/static/editor.js');
  await t.go('/workflows/onboarding', 0);
  const held = await t.next('/static/editor.js');
  await t.until(`${switchesOf()} != null`, 'the glue waits for the bundle');
  const range = await t.js(`(() => { const m = document.querySelector('main'); return m.scrollHeight - m.clientHeight; })()`);
  assert.ok(range > 200, `the page scrolls (range ${range})`);
  const point = await t.js(`(() => { const r = document.querySelector('main').getBoundingClientRect(); return {x: r.x + 20, y: r.y + 120}; })()`);
  await t.scroll(point.x, point.y, Math.min(range, 600));
  await t.until(`document.querySelector('main').scrollTop > 100`, 'the page scrolled');
  await scrollRest(t);
  const before = await t.js(`document.querySelector('main').scrollTop`);
  await t.pass(held); await t.unhold(rule);
  await waitForEditor(t, 0); await waitForEditor(t, 1);
  await t.frames();
  await scrollRest(t);
  const after = await t.js(`document.querySelector('main').scrollTop`);
  assert.ok(Math.abs(after - before) <= 2, `the page was scrolled to ${before} and is at ${after} after the editors mounted`);
});

// Measured (40 runs of this scenario): Chrome re-fetches the edit page on Back, so the form shows B's fresh fields with
// B's version, and Save of that unchanged form is an ordinary save (`update_item` sets `updated`): status 200, the file
// is rewritten and differs from B's bytes in `updated` alone, whenever the clock has reached a later second.
const updatedOf = text => /^updated = "(.*)"$/m.exec(text)?.[1];
const withoutUpdated = text => text.replace(/^updated = ".*"\n/m, '');
async function backAfterOtherWriter(settle) {
  const id = take('editor');
  const a = await openTab({origin: origins.editor, width: 1280, label: 'back A'});
  const b = await openTab({origin: origins.editor, width: 1280, label: 'back B'});
  await a.go('/board');
  await setPrefs(a, {rich: 'off'});
  await a.go(`/items/${id}/edit`);
  await a.click(titleInput); await a.key('End'); await a.type(' typed in A');
  await a.submitted(() => a.click(q('a[data-cancel]')), 'Cancel', 200);
  await b.go(`/items/${id}/edit`);
  await b.click(titleInput); await b.selectAll(); await b.type('Changed in B');
  await b.submitted(() => b.click(saveOf(itemForm)), 'B saves', 200);
  const stored = await readFileOf('editor', `items/${id}.md`);
  await a.back();
  await a.until(`location.pathname === ${j(`/items/${id}/edit`)} && document.readyState === 'complete'`, 'Back to the edit page');
  const shown = await a.js(`${titleInput}.value`);
  // `updated` has a resolution of one second: Save in the same second as B's write cannot show a rewrite, so the
  // clock is waited past B's second, and a rewrite then shows every time.
  if (settle) await a.until(`Date.now() >= ${Date.parse(updatedOf(stored)) + 1000}`, "the clock is past the second of the other writer's write");
  await a.submitted(() => a.click(saveOf(itemForm)), 'Save after Back');
  const status = await a.status();
  const now = await readFileOf('editor', `items/${id}.md`);
  return {status, shown, stored, now};
}
// A Save of the fresh form that Back shows is an ordinary save (DESIGN.md §5.4: each op sets `updated`). Either the
// stale draft is refused (409) and the other writer's bytes stay, or it is saved (200) from a form that showed the
// other writer's fields, and the file then differs from the other writer's in `updated` alone, which is not earlier.
const notEarlier = (now, stored) => Date.parse(updatedOf(now)) >= Date.parse(updatedOf(stored));
await check('back.restored-draft-does-not-take-the-new-version', async () => {
  const {status, shown, stored, now} = await backAfterOtherWriter(true);
  const bad = collect();
  const refused = status === 409 && now === stored;
  const saved = status === 200 && shown === 'Changed in B' && withoutUpdated(now) === withoutUpdated(stored) && notEarlier(now, stored);
  bad.ok(refused || saved, `a draft restored by Back, saved after another writer's change, is refused with 409 and the stored item stays, or is saved from the form that showed the other writer's fields with only \`updated\` moved forward (status ${status}; the form showed ${j(shown)}; stored title changed: ${withoutUpdated(now) !== withoutUpdated(stored)}; updated ${updatedOf(stored)} then ${updatedOf(now)})`);
  bad.ok(/^title = "Changed in B"$/m.test(now), "the other writer's title is still stored (the title line is exactly B's)");
  bad.ok(!now.includes('typed in A'), 'nothing typed in A is stored');
  bad.done();
});
// The same without the clock wait: the Save may fall in the second of the other writer's write, where `updated` cannot move.
await check('back.restored-draft-saved-in-the-same-second-never-overwrites-the-other-writers-change', async () => {
  const {status, shown, stored, now} = await backAfterOtherWriter(false);
  const bad = collect();
  bad.ok(status === 409 || status === 200, `Save after Back is refused with 409 or saved (status ${status})`);
  bad.ok(!now.includes('typed in A'), "the draft typed in A is not stored");
  bad.eq(withoutUpdated(now), withoutUpdated(stored), "every stored field of the other writer's change is as B wrote it (`updated` aside)");
  if (status === 200) bad.eq(shown, 'Changed in B', "the form after Back showed the other writer's title");
  bad.ok(status === 409 ? now === stored : notEarlier(now, stored), `\`updated\` is not earlier than the other writer's (${updatedOf(stored)} then ${updatedOf(now)})`);
  bad.done();
});

// Recorded, not judged: the board's sideways scroll when a peer changes it.
await check('board.record-scroll-left-on-peer-change.1280px', async () => {
  const a = await openTab({origin: origins.board, width: 1280, label: 'scroll A'});
  const b = await openTab({origin: origins.board, width: 1280, label: 'scroll B'});
  await boardTab(a); await boardTab(b);
  const scroller = await a.js(`(() => { let e = ${body('doing')}; while (e && e.scrollWidth <= e.clientWidth + 1) e = e.parentElement; return e && (e.tagName + (e.dataset.live ? '[data-live=' + e.dataset.live + ']' : '')); })()`);
  await a.js(`(() => { let e = ${body('doing')}; while (e && e.scrollWidth <= e.clientWidth + 1) e = e.parentElement; window.__sc = e; e && (e.scrollLeft = 200); })()`);
  const left = await a.js(`window.__sc?.scrollLeft ?? null`);
  const home = await columnOf(b, T4);
  await moveTo(b, T4, home === 'done' ? 'blocked' : 'done');
  await a.until(`${card(T4)}?.closest('[data-column]')?.dataset.column === ${j(home === 'done' ? 'blocked' : 'done')}`, 'the peer change arrives');
  const after = await a.js(`(() => { let e = ${body('doing')}; while (e && e.scrollWidth <= e.clientWidth + 1) e = e.parentElement; return e?.scrollLeft ?? null; })()`);
  console.log(`NOTE board scroll container ${scroller}: scrollLeft ${left} before the peer change, ${after} after`);
  await putBack(b, T4, home, 'board.record-scroll-left-on-peer-change.1280px');
});

// ================================================================ round 2: live update, reconnect, no JavaScript and the stale form
// of the card's "Move to" form and of the advance button of the open todos (v1.3: Items' preset `OPEN_TODOS`, §10.2), each on its
// own check.
const flowTodo = n => `Flow todo ${String(n).padStart(2, '0')}`;
let nextFlowTodo = 1;
const STALE_ADVANCE_MESSAGE = 'stage changed — compare versions below';
const OPEN_TODOS = '/items?kind=todo&state=open&sort=due';
const todoRow = title => `${qa('[data-live=items] [data-item]')}.find(r => r.querySelector('h2 a')?.textContent.trim() === ${j(title)})`;
const todoProgress = (t, title) => t.js(`${todoRow(title)}?.querySelector('progress')?.value ?? null`);
const advanceButton = title => `${todoRow(title)}.querySelector('[data-advance-form] button')`;
const advanceHash = (t, title) => t.js(`${todoRow(title)}?.querySelector('[data-advance-form] input[name=hash]')?.value ?? null`);
async function todosTab(t, title) {
  await t.go(OPEN_TODOS);
  if (!t.noScript) await t.until(`${q('[data-live=items]')} != null`, 'the todo list');
  assert.ok(await t.js(`!!${todoRow(title)}`), `${title} is in the list`);
}
// The list's refresh that another tab's change starts, held back so that the form keeps the old version. With B142-2 the list
// fetches nothing and says "changed elsewhere" (its form is just as old); then there is no request to hold and this gives null.
async function listRefresh(t) {
  let held = null;
  await eventually(async () => {
    held = await t.next(OPEN_TODOS, 0).catch(() => null);
    return held ?? await t.js(`(${q('[data-message]')}?.textContent ?? '').startsWith('changed elsewhere')`);
  }, 'the list refreshes or says that it changed elsewhere');
  return held;
}
// Where a window is, as `left,top widthxheight state`.
const windowOf = async id => (await cdp('Browser.getWindowForTarget', {targetId: id})).windowId;
const boundsOf = async windowId => { const {bounds: b} = await cdp('Browser.getWindowBounds', {windowId}); return `${b.left},${b.top} ${b.width}x${b.height} ${b.windowState}`; };
// The browser places each new window one step further down a cascade of three positions, and a tab whose window the cascade puts
// at the third one (44,44) does not become hidden when another tab of its window is brought in front of it (measured: the cover
// tab is in the window and visible, the tab stays visible, in every third run and only in it). It is the position, not overlap:
// the review put the window at 44,44 in 7 of 7 runs and the check failed every time, and at 400,300 overlapping the witness in
// 3 of 3 and it passed. The browser's mechanism is not explained; the witness and the window of the tab that is hidden are put
// at fixed positions (0,0 and 400,300) in every run.
// Chrome raises the requested 300x200 to its minimum, 500x200.
async function placeWindows(witness, t) {
  await cdp('Browser.setWindowBounds', {windowId: await windowOf(witness.targetId), bounds: {left: 0, top: 0, width: 500, height: 200}});
  await cdp('Browser.setWindowBounds', {windowId: await windowOf(t.targetId), bounds: {left: 400, top: 300, width: 500, height: 200}});
}
// Hides a tab by putting another tab of its window in front of it; `show` puts it back.
async function hideTab(t) {
  const mine = await windowOf(t.targetId);
  await cdp('Target.activateTarget', {targetId: t.targetId});
  const {targetId} = await cdp('Target.createTarget', {url: 'about:blank', newWindow: false});
  const there = await windowOf(targetId);
  await cdp('Target.activateTarget', {targetId});
  t.cover = targetId;
  await t.until('document.hidden', 'the tab is hidden').catch(async e => {
    const states = [];
    for (const other of allTabs) states.push(`${other.label}: ${await other.js('document.visibilityState').catch(() => '?')} in window ${await windowOf(other.targetId).catch(() => '?')}`);
    throw Error(`${e.message}: the tab is in window ${mine} (${await boundsOf(mine).catch(() => '?')}), the cover in window ${there}; ${states.join('; ')}`);
  });
}
async function showTab(t) {
  await cdp('Target.activateTarget', {targetId: t.targetId});
  await cdp('Target.closeTarget', {targetId: t.cover}).catch(() => {});
  await t.until('!document.hidden', 'the tab is shown again');
}
const streams = t => t.requests.filter(r => r.path === '/events').length;
// Lets every held request go and stops holding.
async function release(t, rule) {
  // A request the page itself gave up on is no longer there to let go.
  for (const p of t.paused.splice(0)) await t.pass(p).catch(() => {});
  await t.unhold(rule);
}
// Two columns, neither of them the one the card is in.
const otherColumns = home => ['done', 'blocked', 'todo', 'doing'].filter(c => c !== home).slice(0, 2);
const flowTab = (label, o = {}) => openTab({origin: origins.flow, width: 1280, label, ...o});

// ---- live update
await check('flow.advance.live-update-on-the-todo-list', async () => {
  const title = flowTodo(nextFlowTodo++);
  const a = await flowTab('advance live A'), b = await flowTab('advance live B');
  await todosTab(a, title); await todosTab(b, title);
  await a.js(`window.__same = 'kept'`);
  const before = await todoProgress(a, title), hash = await advanceHash(a, title);
  await b.click(advanceButton(title));
  const bad = collect();
  await a.until(`${todoRow(title)}?.querySelector('progress')?.value > ${before}`, 'the row follows the advance made in another tab').catch(() => {});
  bad.eq(await todoProgress(a, title), before + 1, 'the progress in the first tab');
  bad.eq(await a.js('window.__same'), 'kept', 'the first tab was not reloaded');
  bad.ok((await advanceHash(a, title)) !== hash, 'the advance form carries the new version');
  bad.done();
});
await check('flow.move-to.live-update-on-the-board', async () => {
  const a = await flowTab('move live A'), b = await flowTab('move live B');
  await boardTab(a); await boardTab(b);
  await a.js(`window.__same = 'kept'`);
  const home = await columnOf(a, T2), away = home === 'done' ? 'blocked' : 'done';
  const hash = await a.js(`${card(T2)}.dataset.hash`);
  await moveTo(b, T2, away);
  const bad = collect();
  await a.until(`${card(T2)}?.closest('[data-column],details[data-closed]') && ${card(T2)}.dataset.hash !== ${j(hash)}`, 'the card follows the move made in another tab').catch(() => {});
  bad.eq(await columnOf(a, T2), away, 'the column of the card in the first tab');
  bad.eq(await a.js('window.__same'), 'kept', 'the first tab was not reloaded');
  bad.ok((await a.js(`${card(T2)}.dataset.hash`)) !== hash, 'the card carries the new version');
  await putBack(b, T2, home, 'flow.move-to.live-update-on-the-board');
  bad.done();
});

// ---- reconnect: the stream is closed while the tab is hidden, and the tab catches up when it returns
await check('flow.advance.reconnect-after-the-tab-was-hidden', async () => {
  const title = flowTodo(nextFlowTodo++);
  // The witness comes first: A joins the window of the tab opened just before it, and the cover tab that hides A goes there too.
  const witness = await flowTab('advance reconnect witness');
  const b = await flowTab('advance reconnect B'), a = await flowTab('advance reconnect A', {newWindow: false});
  await placeWindows(witness, a);
  await todosTab(a, title); await todosTab(b, title); await todosTab(witness, title);
  await eventually(() => streams(a) >= 1, 'the first tab opened its event stream');
  await a.js(`window.__same = 'kept'`);
  const before = await todoProgress(a, title), opened = streams(a);
  await hideTab(a);
  await b.click(advanceButton(title));
  await eventually(async () => (await todoProgress(b, title)) === before + 1, 'the second tab shows its own advance');
  // A third, visible tab proves that the change reached the server and the event stream; a connected tab would have it now.
  await eventually(async () => (await todoProgress(witness, title)) === before + 1, 'a visible third tab received the change through its stream');
  await delay(300);
  const bad = collect();
  // The text is read 300 ms after a visible tab had the change: a hidden tab that kept its stream open could still be behind, and one
  // that is connected and slow would pass. Only the stream counts show the disconnect and the reconnect (core.js closes the stream on
  // `hidden` and opens a new one on return), the last one below is the assertion that shows a missed reconnect.
  bad.eq(await todoProgress(a, title), before, 'the hidden tab shows what it showed 300 ms after a visible tab had the change (supporting only; it passes for a slow connected tab)');
  bad.eq(streams(a), opened, 'a hidden tab opens no new stream (a tab that reopened a stream while hidden fails here)');
  await showTab(a);
  await a.until(`${todoRow(title)}?.querySelector('progress')?.value > ${before}`, 'the returning tab catches up').catch(() => {});
  bad.eq(await todoProgress(a, title), before + 1, 'the progress after the tab returned');
  bad.eq(await a.js('window.__same'), 'kept', 'the returning tab was not reloaded');
  bad.ok(streams(a) > opened, 'the returning tab opened its stream again (this is the assertion that shows a missed reconnect: a tab whose stream stayed open while hidden passes the text assertions)');
  bad.done();
});
await check('flow.move-to.reconnect-after-the-tab-was-hidden', async () => {
  const witness = await flowTab('move reconnect witness');
  const b = await flowTab('move reconnect B'), a = await flowTab('move reconnect A', {newWindow: false});
  await placeWindows(witness, a);
  await boardTab(a); await boardTab(b); await boardTab(witness);
  await eventually(() => streams(a) >= 1, 'the first tab opened its event stream');
  await a.js(`window.__same = 'kept'`);
  const home = await columnOf(a, T3), away = home === 'done' ? 'blocked' : 'done';
  const opened = streams(a);
  await hideTab(a);
  await moveTo(b, T3, away);
  await eventually(async () => (await columnOf(b, T3)) === away, 'the second tab shows its own move');
  // A third, visible tab proves that the change reached the server and the event stream; a connected tab would have it now.
  await eventually(async () => (await columnOf(witness, T3)) === away, 'a visible third tab received the change through its stream');
  await delay(300);
  const bad = collect();
  // See the advance check: the text after 300 ms is supporting only, the stream counts show the disconnect and the reconnect.
  bad.eq(await columnOf(a, T3), home, 'the hidden tab shows what it showed 300 ms after a visible tab had the change (supporting only; it passes for a slow connected tab)');
  bad.eq(streams(a), opened, 'a hidden tab opens no new stream (a tab that reopened a stream while hidden fails here)');
  await showTab(a);
  await a.until(`${card(T3)}?.closest('[data-column],details[data-closed]')?.dataset.column === ${j(away)} || ${card(T3)}?.closest('details[data-closed]')?.dataset.closed === ${j(away)}`, 'the returning tab catches up').catch(() => {});
  bad.eq(await columnOf(a, T3), away, 'the column of the card after the tab returned');
  bad.eq(await a.js('window.__same'), 'kept', 'the returning tab was not reloaded');
  bad.ok(streams(a) > opened, 'the returning tab opened its stream again (this is the assertion that shows a missed reconnect: a tab whose stream stayed open while hidden passes the text assertions)');
  await putBack(b, T3, home, 'flow.move-to.reconnect-after-the-tab-was-hidden');
  bad.done();
});

// ---- use without JavaScript
await check('flow.advance.without-javascript-on-the-todo-list', async () => {
  const title = flowTodo(nextFlowTodo++);
  const t = await flowTab('advance no JS', {script: false, width: 390, touch: true});
  await todosTab(t, title);
  const before = await todoProgress(t, title), hash = await advanceHash(t, title);
  const bad = collect();
  await t.submitted(() => t.click(advanceButton(title)), 'advance', 200);
  bad.eq(await t.page(), OPEN_TODOS, 'the page comes back to the list it was on');
  bad.eq(await todoProgress(t, title), before + 1, 'the progress after the advance');
  bad.ok((await advanceHash(t, title)) !== hash, 'the advance form carries the new version');
  bad.done();
});
// "Move to" without JavaScript, with its redirect and its Undo: `board.move-to.without-javascript.*`.

// ---- the stale form
await check('flow.advance.stale-form-with-javascript', async () => {
  const title = flowTodo(nextFlowTodo++);
  const a = await flowTab('advance stale A'), b = await flowTab('advance stale B');
  await todosTab(a, title); await todosTab(b, title);
  const before = await todoProgress(a, title);
  // The list of the first tab is held back from refreshing: its form shows the old version.
  const rule = await a.hold(OPEN_TODOS);
  await b.click(advanceButton(title));
  await eventually(async () => (await todoProgress(b, title)) === before + 1, 'the second tab advanced');
  const refresh = await listRefresh(a);
  await a.click(advanceButton(title));
  const bad = collect();
  await a.until(`!!${comparison}`, 'the stale advance is refused with a comparison').catch(() => {});
  bad.ok(await a.js(`!!${comparison}`), 'the stale advance shows the comparison of both versions');
  bad.eq(await messageText(a), STALE_ADVANCE_MESSAGE, 'the status says the stage changed');
  if (refresh) await a.pass(refresh).catch(() => {});
  await release(a, rule);
  await todosTab(b, title);
  bad.eq(await todoProgress(b, title), before + 1, 'one advance was applied, not two');
  bad.done();
});
// §11: after successful Apply, focus follows the replaced advance button even when its label or progress changes.
// The advance button is on Items' open todos (the item page has none): a stale advance from A, the comparison, Apply.
for (const keyboard of [true, false]) {
  await check(`item.apply.focus-follows-the-advance-button.${keyboard ? 'keyboard' : 'mouse'}`, async () => {
    const title = flowTodo(nextFlowTodo++);
    const a = await flowTab('advance apply A'), b = await flowTab('advance apply B');
    await todosTab(a, title); await todosTab(b, title);
    const progress0 = await todoProgress(b, title);
    const rule = await a.hold(OPEN_TODOS);
    await b.click(advanceButton(title));
    await eventually(async () => (await todoProgress(b, title)) === progress0 + 1, 'the second tab advanced');
    const refresh = await listRefresh(a);
    await a.js(`window.__same = 'kept'`);
    const shownBefore = () => a.js(`(() => { const r = ${todoRow(title)}; return {label: r?.querySelector('[data-advance-form] button')?.textContent.trim() ?? null, progress: r?.querySelector('progress')?.value ?? null}; })()`);
    const before = await shownBefore();
    if (keyboard) { await a.tabTo(advanceButton(title)); await a.key('Enter'); } else await a.click(advanceButton(title));
    await a.until(`!!${comparison}`, 'the stale advance is refused with a comparison');
    await release(a, rule);
    const apply = `${comparison}.querySelector('form[data-unsaved] button')`;
    if (keyboard) { await a.tabTo(apply); await a.key('Enter'); } else await a.click(apply);
    await a.until(`!${comparison}`, 'Apply succeeded and the comparison closed');
    await a.until(`(${todoRow(title)}?.querySelector('progress')?.value ?? null) !== ${j(before.progress)}`, 'the row of tab A shows the advance made by Apply').catch(async e => { throw Error(`${e.message} (the status says ${j(await messageText(a))}; A's reads of the list: ${j(a.requests.filter(r => r.path.startsWith('/items?')).map(r => `${r.type} ${r.status ?? 'no answer'}`))}; the row shows ${j(await shownBefore())}, it showed ${j(before)})`); });
    await a.frames();
    const bad = collect();
    const after = await shownBefore();
    const active = await a.js(`(() => { const e = document.activeElement, b = ${advanceButton(title)}; return {isButton: !!b && e === b, connected: !!e?.isConnected, tag: e?.tagName, label: e?.textContent?.trim().slice(0, 40)}; })()`);
    bad.ok(active.isButton, `after Apply the focus is on the advance button now in the row (the focus is on ${j(active)})`);
    bad.ok(after.label !== before.label || after.progress !== before.progress, `the label or the progress changed (before ${j(before)}, after ${j(after)})`);
    bad.eq(after.progress, progress0 + 2, 'two advances were applied (B\'s and the one Apply made)');
    bad.eq(await a.js('window.__same'), 'kept', 'the tab was not reloaded');
    bad.done();
  });
}

await check('flow.advance.stale-form-without-javascript', async () => {
  const title = flowTodo(nextFlowTodo++);
  const a = await flowTab('advance stale no JS A', {script: false}), b = await flowTab('advance stale no JS B');
  await todosTab(a, title); await todosTab(b, title);
  const before = await todoProgress(a, title);
  await b.click(advanceButton(title));
  await eventually(async () => (await todoProgress(b, title)) === before + 1, 'the second tab advanced');
  const bad = collect();
  await a.submitted(() => a.click(advanceButton(title)), 'the stale advance');
  bad.eq(await a.status(), 409, 'the answer to a stale advance' + await a.diagnose(409));
  await todosTab(b, title);
  bad.eq(await todoProgress(b, title), before + 1, 'one advance was applied, not two');
  bad.done();
});
// The "Move to" form posts natively with or without JavaScript; only a drop and Undo go through `fetch`.
async function staleMove(a, b, {rule} = {}) {
  const home = await columnOf(b, T3);
  const [first, second] = otherColumns(home);
  return {home, first, second};
}
for (const script of [true, false]) {
  await check(`flow.move-to.stale-form-${script ? 'with' : 'without'}-javascript`, async () => {
    const a = await flowTab('move stale A', {script}), b = await flowTab('move stale B');
    if (script) await boardTab(a); else await a.go('/board');
    await boardTab(b);
    const {home, first, second} = await staleMove(a, b);
    const rule = script ? await a.hold('/board') : null;
    try {
      await moveTo(b, T3, first);
      await eventually(async () => (await columnOf(b, T3)) === first, 'the second tab moved the card');
      const refresh = script ? await a.next('/board') : null;
      const bad = collect();
      await a.submitted(() => moveTo(a, T3, second), 'the stale move');
      bad.eq(await a.status(), 409, 'the answer to a stale move' + await a.diagnose(409));
      bad.ok(await a.js(`!!${q('[data-board]')}`), 'the answer shows the board');
      if (refresh) await a.pass(refresh).catch(() => {});
      await boardTab(b);
      bad.eq(await columnOf(b, T3), first, 'the card stays where the other tab put it');
      bad.done();
    } finally {
      if (rule) await release(a, rule).catch(() => {});
      await putBack(b, T3, home, `flow.move-to.stale-form-${script ? 'with' : 'without'}-javascript`);
    }
  });
}
// A drop that is stale is refused through `fetch`, and says so in the move message.
await check('flow.move-to.stale-drop-says-not-moved-and-changed-elsewhere', async () => {
  const a = await flowTab('stale drop A'), b = await flowTab('stale drop B');
  await boardTab(b);
  // The drag goes from "doing" to "blocked", two columns that are side by side in the window (a column scrolled out of view
  // takes no drop); a card that an earlier check left elsewhere is put there first.
  if ((await columnOf(b, T3)) !== 'doing') { await moveLanded(b, T3, 'doing', 'the setup puts T3 in "doing"'); await boardTab(b); }
  await boardTab(a);
  const home = await columnOf(a, T3);
  const [first, second] = otherColumns(home);
  const rule = await a.hold('/board');
  try {
    await moveTo(b, T3, first);
    await eventually(async () => (await columnOf(b, T3)) === first, 'the second tab moved the card');
    const refresh = await a.next('/board');
    await a.js(`window.__same = 'kept'`);
    await a.reveal(body(second));
    const from = await cardPoint(a, T3);
    await a.drag(from, await a.js(`(() => { const r = ${body(second)}.getBoundingClientRect(); return {x: r.x + r.width / 2, y: r.y + Math.min(r.height / 2, 30)}; })()`));
    const bad = collect();
    await a.until(`(${q('[data-move-message] [data-toast]')}?.textContent.trim() ?? '') !== ''`, 'the stale drop is answered in the toast').catch(() => {});
    const message = await a.js(`${q('[data-move-message]')}?.textContent.trim() ?? ''`);
    bad.ok(/The card was not moved/.test(message), `the message says the card was not moved: ${j(message)} (${home} to ${first} by B, ${second} by A; A posted ${j(cardPosts(a).map(r => r.path))}; T3 in ${await columnOf(a, T3)} in A)`);
    bad.ok(/changed elsewhere/.test(message), `and that it changed elsewhere: ${j(message)}`);
    bad.eq(await a.js('window.__same'), 'kept', 'the page was not reloaded');
    await a.pass(refresh).catch(() => {});
    await release(a, rule);
    await boardTab(b);
    bad.eq(await columnOf(b, T3), first, 'the card stays where the other tab put it');
    bad.done();
  } finally {
    await release(a, rule).catch(() => {});
    await putBack(b, T3, home, 'flow.move-to.stale-drop-says-not-moved-and-changed-elsewhere');
  }
});

// ---- Undo within a column, after a reload
for (const width of [1280, 768]) {
  await check(`board.undo.within-a-column.${width}px`, async () => {
    const t = await flowTab('undo within', {width});
    await boardTab(t);
    const bad = collect();
    let column = 'doing', o = await order(t, column);
    for (const c of ['todo', 'doing', 'blocked', 'done']) { const cards = await order(t, c); if (cards.length > o.length || (o.length < 2 && cards.length >= 2)) { column = c; o = cards; } }
    bad.ok(o.length >= 2, `a column has two open cards: ${column} ${j(o)}`);
    const mover = o.at(-1);
    await t.reveal(card(o[0]));
    await t.drag(await cardPoint(t, mover), await topOf(t, o[0]));
    await settle(t, async () => (await order(t, column))[0] === mover, 'the card is first');
    bad.eq((await order(t, column))[0], mover, 'the card dragged to the top of its column');
    await settle(t, () => t.js(`!!${undoButton}`), 'an Undo button in the message');
    bad.ok(await t.js(`!!${undoButton}`), 'the message offers Undo');
    if (await t.js(`!!${undoButton}`)) {
      await t.click(undoButton);
      await settle(t, async () => j(await order(t, column)) === j(o), 'the order is back');
    }
    bad.eq(await order(t, column), o, 'the order of the column after Undo');
    await boardTab(t);
    bad.eq(await order(t, column), o, 'the order of the column after Undo and a reload');
    bad.done();
  });
}

// ================================================================ a sibling draft after an Apply
async function siblingDrafts(t) {
  await openStageOptions(t, 's20002'); await typeDraft(t, 's20002', ' sib-two');
  await openStageOptions(t, 's20003'); await typeDraft(t, 's20003', ' sib-three');
  return {two: await revisionOf(t, optionsOf('s20002')), three: await revisionOf(t, optionsOf('s20003'))};
}
// The status check goes first: a stage of a fresh item takes "Blocked"; after the other check ticked the first stage it does not.
await check('item.sibling-draft.after-only-its-siblings-apply.keeps-its-hash-and-gets-the-409-with-its-text', async () => {
  const t = await flowTab('sibling alone');
  await t.go(itemUrl(T1));
  await openStageOptions(t, 's20003'); await typeDraft(t, 's20003', ' alone-three');
  const hash = await revisionOf(t, optionsOf('s20003'));
  // The Options of s20002 apply a status through the enhanced form: no second writer, no refusal.
  await openStageOptions(t, 's20002');
  await choose(t, statusSelect('s20002'), 'Blocked');
  await t.click(setStatusButton('s20002'));
  await t.until(`/stage saved/.test(${q('[data-message]')}?.textContent ?? '')`, 'the status of the sibling was saved').catch(async e => { throw Error(`${e.message}: message ${j(await messageText(t))}, comparison ${await t.js(`!!${comparison}`)}`); });
  const bad = collect();
  bad.eq(await revisionOf(t, optionsOf('s20003')), hash, 'the draft keeps its original hash after its sibling was applied');
  bad.eq(await t.js(`${renameField('s20003')}.value`), draftOf(t, 's20003'), 'the draft keeps its text');
  await t.submitted(() => t.click(buttonIn(optionsOf('s20003'), 'action', 'rename')), 'Save name of the draft', 409);
  bad.eq(await t.status(), 409, 'the draft submitted after only its sibling was applied gets the 409 of its original hash' + await t.diagnose(409));
  bad.eq(await t.js(`${q('form[data-unsaved] input[name=text]')}?.value ?? ''`), draftOf(t, 's20003'), 'the 409 page shows the typed text');
  bad.done();
});
// §10.3 "Live stage entries": an open control keeps the version it was opened with and, submitted, gets the 409 of that
// version with its text, whatever was written to the item since, its own tab's Apply included.
await check('item.sibling-draft.after-a-second-writer-and-apply.keeps-its-hash-and-gets-the-409-with-its-text', async () => {
  const a = await flowTab('sibling A'), b = await flowTab('sibling B');
  await a.go(itemUrl(T1)); await b.go(itemUrl(T1));
  const drafts = await siblingDrafts(a);
  // The first tab's page is held back from refreshing, so that its tick is certainly the stale one. B ticks twice, so that the
  // stored value is `shown` again and only an Apply that stores A's tick can change it.
  const shown = await ticked(a, 's20001');
  const rule = await a.hold(itemUrl(T1));
  await secondWriterRestores(b, 's20001', drafts.three, t => revisionOf(t, optionsOf('s20003')));
  const refresh = await a.next(itemUrl(T1));
  await tick(a, 's20001');
  await a.until(`!!${comparison}`, 'the stale tick is refused with a comparison');
  if (refresh) await a.pass(refresh).catch(() => {});
  await release(a, rule);
  await a.click(`${comparison}.querySelector('form[data-unsaved] button')`);
  await a.until(`!${comparison}`, 'Apply succeeded');
  const SAVED = 'stage saved — open forms kept their original versions';
  await a.until(`${q('[data-message]')}.textContent === ${j(SAVED)}`, `the refresh after Apply was rendered (exact message ${j(SAVED)})`).catch(async e => { throw Error(`${e.message}: the message is ${j(await messageText(a))}`); });
  const bad = collect();
  bad.eq(await ticked(a, 's20001'), shown === 'true' ? 'false' : 'true', `aria-checked of the quick checkbox after Apply (A showed ${j(shown)} when it ticked and B had stored that value again, so Apply stored the other)`);
  await eventually(async () => (await ticked(b, 's20001')) === (shown === 'true' ? 'false' : 'true'), 'tab B shows the value that Apply stored').catch(() => {});
  bad.eq(await ticked(b, 's20001'), shown === 'true' ? 'false' : 'true', 'tab B shows the value that Apply stored (its live refresh has reached it)');
  bad.eq(await revisionOf(a, optionsOf('s20003')), drafts.three, 'the sibling draft keeps its original hash after Apply');
  bad.eq(await revisionOf(a, optionsOf('s20002')), drafts.two, 'the other sibling draft keeps its original hash too');
  await a.submitted(() => a.click(buttonIn(optionsOf('s20003'), 'action', 'rename')), 'Save name of the sibling', 409);
  bad.eq(await a.status(), 409, 'the sibling draft submitted after the Apply gets the 409 of its original hash' + await a.diagnose(409));
  bad.eq(await a.js(`${q('form[data-unsaved] input[name=text]')}?.value ?? ''`), draftOf(a, 's20003'), 'the 409 page shows the typed text of the sibling draft');
  bad.done();
});

// ================================================================ round 2: the list of "Own" (editor and preview)
// ---- Vim by keyboard alone: after the page opened no mouse event is sent
await check('vim.q.keyboard-only-refused-then-q!-leaves', async () => {
  const id = take('editor');
  const t = await openTab({origin: origins.editor, width: 1280, label: ':q keyboard'});
  await vimEditPage(t, 'editor', id);
  const mouseBefore = t.requests.length;
  await t.tabTo(titleInput);
  await t.type(' by keys');
  const reached = await t.tabTo(cmContent(0));
  const bad = collect();
  bad.ok(reached > 0, `Tab moved the focus from the title to the editor (${reached} presses)`);
  await ex(t, ':q');
  await t.until(`${vimPanel()}.includes('unsaved changes')`, 'vim says "unsaved changes"').catch(() => {});
  const panel = await t.js(vimPanel());
  bad.ok(/unsaved changes/.test(panel) && /:q! discards/.test(panel), `:q is refused with the three hints; the panel says ${j(panel)}`);
  bad.eq(await t.page(), `/items/${id}/edit`, 'still on the edit page after :q');
  const stored = await readFileOf('editor', `items/${id}.md`);
  await t.submitted(() => ex(t, ':q!'), ':q!', 200);
  bad.eq(await t.page(), `/items/${id}`, ':q! leaves for the cancel link');
  bad.eq(await readFileOf('editor', `items/${id}.md`), stored, ':q! leaves the stored item as it was');
  bad.done();
});

// ---- a fenced code block of the rendered preview, selected with a real mouse drag
const fenceSource = 'fn main() {\n    let answer = 42;\n    println!("{answer}");\n}';
await check('preview.fenced-code-is-selectable-by-a-mouse-drag-and-equals-its-source.1280px.mouse', async () => {
  const t = await openTab({origin: origins.preview, width: 1280, label: 'fence select'});
  await previewPage(t, {rich: 'on', vim: 'off', preview: 'on'});
  await focusEditor(t); await t.selectAll();
  await t.insert(`Before the fence\n\n\x60\x60\x60rust\n${fenceSource}\n\x60\x60\x60\n\nAfter the fence\n`);
  await t.until(`${previewBox}.textContent.includes('let answer = 42')`, 'the preview shows the fenced block');
  await t.frames();
  const pre = `${previewBox}.querySelector('pre')`;
  const box = await t.rect(pre);
  const bad = collect();
  bad.ok(!!box && box.w > 20 && box.h > 20, `the block has a box: ${j(box)}`);
  // A real press at the start of the block, a drag, a release at its end.
  const from = {x: box.x + 2, y: box.y + 2}, to = {x: box.x + box.w - 2, y: box.y + box.h - 2};
  await t.send('Input.dispatchMouseEvent', {type: 'mouseMoved', x: from.x, y: from.y});
  await t.send('Input.dispatchMouseEvent', {type: 'mousePressed', x: from.x, y: from.y, button: 'left', buttons: 1, clickCount: 1});
  for (let i = 1; i <= 10; ++i) await t.send('Input.dispatchMouseEvent', {type: 'mouseMoved', x: from.x + (to.x - from.x) * i / 10, y: from.y + (to.y - from.y) * i / 10, button: 'left', buttons: 1});
  await t.send('Input.dispatchMouseEvent', {type: 'mouseReleased', x: to.x, y: to.y, button: 'left', buttons: 0, clickCount: 1});
  await t.frames();
  const selected = await t.js(`getSelection().toString()`);
  bad.eq(selected.replace(/\n$/, ''), fenceSource, 'the dragged selection equals the source of the fence');
  bad.ok(await t.js(`${pre}.contains(getSelection().anchorNode)`), 'the selection starts inside the block');
  bad.done();
});

// ---- Preview at 390 px with touch: position and focus after a delayed mount
await check('preview.390px.touch.position-and-focus-after-a-delayed-mount', async () => {
  const t = await openTab({origin: origins.preview, width: 390, touch: true, label: 'preview delayed mount'});
  await t.go('/board');
  await setPrefs(t, {rich: 'on', vim: 'off', preview: 'on'});
  const rule = await t.hold('/static/editor.js');
  await t.go(`/items/${N2}/edit`, 0);
  const held = await t.next('/static/editor.js');
  await t.until(`${switchesOf()} != null`, 'the glue waits for the bundle');
  await t.click(textareaOf()); await t.selectAll(); await t.insert(longText);
  await t.until(`${previewBox}.textContent.includes('Line 400')`, 'previewed');
  const box = await t.rect(textareaOf());
  const range = await t.js(`${textareaOf()}.scrollHeight - ${textareaOf()}.clientHeight`);
  await t.scroll(box.x + box.w / 2, box.y + Math.min(box.h / 2, 120), Math.round(range * 0.6));
  await t.click(paneBtn('Read'));
  await t.until(`${previewBox}.checkVisibility()`, 'the Preview pane opens');
  await t.frames();
  const active = `(() => { let a = document.activeElement; while (a?.shadowRoot?.activeElement) a = a.shadowRoot.activeElement; return a ? a.tagName + ':' + (a.textContent ?? '').trim().slice(0, 20) : null; })()`;
  const fractionOf = `(() => { const e = ${previewBox}; return e.scrollTop / Math.max(1, e.scrollHeight - e.clientHeight); })()`;
  const before = await t.js(fractionOf), focusBefore = await t.js(active), pageBefore = await t.js(`document.querySelector('main').scrollTop`);
  await t.pass(held); await t.unhold(rule);
  await t.until(mounted(), 'the editor mounted');
  await t.frames();
  const bad = collect();
  bad.ok(before > 0.1, `the preview was scrolled before the mount (${before.toFixed(3)})`);
  bad.ok(await t.js(`${previewBox}.checkVisibility()`), 'the Preview pane is still the one shown');
  bad.ok(Math.abs((await t.js(fractionOf)) - before) <= 0.02, `the preview stays at ${before.toFixed(3)}; it is at ${(await t.js(fractionOf)).toFixed(3)}`);
  bad.eq(await t.js(active), focusBefore, 'the focus stays where it was (the editor does not take it)');
  bad.ok(Math.abs((await t.js(`document.querySelector('main').scrollTop`)) - pageBefore) <= 1, 'the page stays where it was');
  bad.done();
});

// ---- the plain Preview button: Back returns to the form (DESIGN.md §10.3 "Kept forms retain their original versions")
async function plainPreviewThenBack({otherWriter}) {
  const id = take('editor');
  const a = await openTab({origin: origins.editor, width: 390, touch: true, script: false, label: 'plain preview back'});
  await a.go(`/items/${id}/edit`);
  const hash = await a.js(`${q('form[data-draft] input[name=hash]')}.value`);
  const stored0 = await readFileOf('editor', `items/${id}.md`);
  const draft = 'A draft typed before Preview';
  await a.click(textareaOf()); await a.selectAll(); await a.type(draft);
  await a.submitted(() => a.click(`${qa('form[data-draft] button')}.find(x => x.value === 'preview')`), 'the Preview button', 200);
  if (otherWriter) {
    const b = await openTab({origin: origins.editor, width: 1280, label: 'plain preview back B'});
    await b.go('/board'); await setPrefs(b, {rich: 'off'});
    await b.go(`/items/${id}/edit`);
    await b.click(titleInput); await b.selectAll(); await b.type('Changed by the other writer');
    await b.submitted(() => b.click(saveOf(itemForm)), 'B saves', 200);
  }
  const stored = await readFileOf('editor', `items/${id}.md`);
  await a.back();
  await a.until(`location.pathname === ${j(`/items/${id}/edit`)} && document.readyState === 'complete'`, 'Back to the form');
  return {a, id, hash, draft, stored0, stored};
}
await check('preview.plain-button-without-javascript.back-with-no-other-writer-keeps-the-draft-and-the-version-it-showed', async () => {
  const {a, id, hash, draft, stored0} = await plainPreviewThenBack({otherWriter: false});
  const bad = collect();
  bad.eq(await a.js(`${textareaOf()}.value`), draft, 'Back returns to the form with the draft');
  bad.eq(await a.js(`${q('form[data-draft] input[name=hash]')}.value`), hash, 'the form still carries the version it showed');
  bad.eq(await readFileOf('editor', `items/${id}.md`), stored0, 'Preview and Back stored nothing');
  bad.done();
});
await check('preview.plain-button-without-javascript.back-after-another-writers-change-shows-fresh-fields-or-refuses-the-save', async () => {
  const {a, id, hash, draft, stored} = await plainPreviewThenBack({otherWriter: true});
  const bad = collect();
  const shown = await a.js(`${textareaOf()}.value`), shownHash = await a.js(`${q('form[data-draft] input[name=hash]')}.value`);
  const fresh = shownHash !== hash && shown !== draft, kept = shownHash === hash && shown === draft;
  bad.ok(fresh || kept, `after Back the form shows fresh fields with the new version, or the draft with the version it showed; it shows ${j(shown)} with ${shownHash === hash ? 'the old' : 'a new'} version`);
  await a.submitted(() => a.click(saveOf(itemForm)), 'Save after Back');
  const status = await a.status(), now = await readFileOf('editor', `items/${id}.md`);
  bad.ok(/^title = "Changed by the other writer"$/m.test(now), "the other writer's title is still stored (the title line is exactly the other writer's)");
  bad.ok(kept ? status === 409 && now === stored : !now.includes(draft), `a save of the draft against the changed version is refused, not applied (status ${status})`);
  bad.ok(kept ? now === stored : status === 200 && withoutUpdated(now) === withoutUpdated(stored) && notEarlier(now, stored), `the stored item is the other writer's, exactly, with at most \`updated\` moved forward (status ${status}; updated ${updatedOf(stored)} then ${updatedOf(now)})`);
  bad.done();
});

// ================================================================ round 2: the mount rules (DESIGN.md §10.3 "Mount")
async function glueHeld(t, path, {vim = 'on', bundle = false} = {}) {
  await t.go('/board');
  await setPrefs(t, {rich: 'on', vim, preview: 'off'});
  const glue = await t.hold('/static/editor-glue.js');
  const bundleRule = bundle ? await t.hold('/static/editor.js') : null;
  await t.go(path, 0);
  const heldGlue = await t.next('/static/editor-glue.js');
  await t.until(`${textareaOf()} != null`, 'the page is there without the glue');
  return {glue, heldGlue, bundleRule};
}
const hostFocused = i => `(() => { const h = ${textareaOf(i)}.nextElementSibling; return !!h && document.activeElement === h; })()`;
const anyEditorFocused = `${qa('textarea[data-editor]')}.some(x => x.nextElementSibling && document.activeElement === x.nextElementSibling)`;

await check('mount.late-glue.typed-then-clicked-elsewhere-before-glue-mounts-normal-without-focus', async () => {
  const id = take('editor');
  const t = await openTab({origin: origins.editor, width: 1280, label: 'late glue elsewhere'});
  const {glue, heldGlue} = await glueHeld(t, `/items/${id}/edit`);
  await t.click(textareaOf()); await t.selectAll(); await t.type('Typed before the glue');
  // v1.3: the editor page's title is visually hidden (the bar has the breadcrumb); the first heading or paragraph that shows.
  await t.click(`${qa('main h1, main h2, main p')}.find(e => e.checkVisibility() && e.getBoundingClientRect().width > 40)`);
  assert.ok(await t.js(`document.activeElement !== ${textareaOf()}`), 'the click elsewhere moved the focus away from the textarea');
  await t.pass(heldGlue); await t.unhold(glue);
  await waitForEditor(t);
  const bad = collect();
  bad.ok(!(await t.js(anyEditorFocused)), 'the editor did not take the focus');
  bad.eq(await t.js(`${textareaOf()}.value`), 'Typed before the glue', 'the typed text is in the editor');
  // The mode shows as a block cursor only in a focused editor: a real click on the text does not change the mode.
  await t.click(cmContent(0));
  await modeKnown(t);
  bad.ok(await t.js(inNormal()), 'the editor mounted in Normal mode');
  await t.submitted(() => t.click(saveOf(itemForm)), 'Save', 200);
  bad.eq(await poolBody('editor', id), 'Typed before the glue', 'the stored body');
  bad.done();
});

await check('mount.late-glue.workflow-form-only-the-second-field-typed-and-focused-starts-only-that-editor-in-insert', async () => {
  const t = await openTab({origin: origins.editor, width: 1280, label: 'late glue second'});
  const {glue, heldGlue} = await glueHeld(t, '/workflows/onboarding');
  const first = await t.js(`${textareaOf(0)}.value`);
  await openAround(t, textareaOf(1));
  await t.click(textareaOf(1)); await t.selectAll(); await t.type('Only the second');
  await t.pass(heldGlue); await t.unhold(glue);
  await waitForEditor(t, 0); await waitForEditor(t, 1);
  await modeKnown(t, 0); await modeKnown(t, 1);
  const bad = collect();
  bad.ok(!(await t.js(inNormal(1))), 'the second editor starts in Insert');
  bad.ok(await t.js(hostFocused(1)), 'the second editor holds the focus');
  bad.ok(!(await t.js(hostFocused(0))), 'the first editor does not');
  await t.type(' and later');
  bad.eq(await t.js(`${textareaOf(1)}.value`), 'Only the second and later', 'later keys continue as text in the second field');
  bad.eq(await t.js(`${textareaOf(0)}.value`), first, 'the first field is untouched');
  await openAround(t, textareaOf(0));
  await t.click(cmContent(0));
  await modeKnown(t, 0);
  bad.ok(await t.js(inNormal(0)), 'the first editor started in Normal');
  bad.done();
});

for (const between of [true, false]) {
  await check(`mount.glue-and-bundle-held.glue-released-first.${between ? 'typed-while-the-bundle-loads' : 'nothing-typed-after-the-glue'}`, async () => {
    const id = take('editor');
    const t = await openTab({origin: origins.editor, width: 1280, label: 'glue and bundle'});
    const {glue, heldGlue, bundleRule} = await glueHeld(t, `/items/${id}/edit`, {bundle: true});
    await t.click(textareaOf()); await t.selectAll(); await t.type('Before the glue');
    // The bundle is asked for by the glue, so the glue can only be released first.
    await t.pass(heldGlue); await t.unhold(glue);
    const heldBundle = await t.next('/static/editor.js');
    await t.until(`${switchesOf()} != null`, 'the glue ran');
    if (between) await t.type(' and while loading');
    const typed = between ? 'Before the glue and while loading' : 'Before the glue';
    await t.pass(heldBundle); await t.unhold(bundleRule);
    await t.until(mounted(), 'the editor mounted');
    await modeKnown(t);
    const bad = collect();
    bad.ok(!(await t.js(inNormal())), 'the editor starts in Insert');
    await t.type(' end');
    bad.eq(await t.js(`${textareaOf()}.value`), `${typed} end`, 'every key was text');
    await t.submitted(() => t.click(saveOf(itemForm)), 'Save', 200);
    bad.eq(await poolBody('editor', id), `${typed} end`, 'the stored body');
    bad.done();
  });
}

await check('mount.409-page-rendered-again-mounts-normal-and-takes-no-focus', async () => {
  const id = take('editor');
  const a = await openTab({origin: origins.editor, width: 1280, label: '409 mount A'});
  const b = await openTab({origin: origins.editor, width: 1280, label: '409 mount B'});
  await a.go('/board'); await setPrefs(a, {rich: 'on', vim: 'on', preview: 'off'});
  await a.go(`/items/${id}/edit`); await waitForEditor(a);
  await b.go(`/items/${id}/edit`);
  await b.click(titleInput); await b.selectAll(); await b.type('Changed by B');
  await b.submitted(() => b.click(saveOf(itemForm)), 'B saves', 200);
  await a.click(titleInput);
  const titleInA = await a.js(`${titleInput}.value`);
  await a.key('End'); await a.type(' typed in A');
  await a.submitted(() => a.click(saveOf(itemForm)), 'A saves a stale version', 409);
  await waitForEditor(a);
  const bad = collect();
  bad.eq(await a.status(), 409, 'the answer is the 409 page' + await a.diagnose(409));
  bad.ok(await a.js(`!!${q('form[data-unsaved]')}`), 'the form is rendered again with data-unsaved');
  bad.ok(!(await a.js(anyEditorFocused)), 'the editor takes no focus');
  bad.eq(await a.js(`${titleInput}.value`), `${titleInA} typed in A`, 'the typed title is shown again');
  await a.click(cmContent(0));
  await modeKnown(a);
  bad.ok(await a.js(inNormal()), 'the editor mounted in Normal');
  bad.done();
});

// ---- the page keeps its place when the editors mount (item edit page and workflow form)
const topOfField = i => `(() => { const t = ${textareaOf(i)}; const e = t.nextElementSibling && t.hidden !== false && getComputedStyle(t).display === 'none' ? t.nextElementSibling : t; return e.getBoundingClientRect().top; })()`;
async function scrollCase(t, path, focus, {fieldCount, toEnd = false, mid = false}) {
  await t.go('/board');
  await setPrefs(t, {rich: 'on', vim: 'off', preview: 'off'});
  const rule = await t.hold('/static/editor.js');
  await t.go(path, 0);
  const held = await t.next('/static/editor.js');
  await t.until(`${switchesOf()} != null`, 'the glue waits for the bundle');
  if (focus === 'title') await t.click(titleInput);
  else if (typeof focus === 'number') { await openAround(t, textareaOf(focus)); await t.click(textareaOf(focus)); }
  const range = await t.js(`(() => { const m = document.querySelector('main'); return m.scrollHeight - m.clientHeight; })()`);
  const point = await t.js(`(() => { const r = document.querySelector('main').getBoundingClientRect(); return {x: r.x + 6, y: r.y + 120}; })()`);
  // Mid-page: the click may have scrolled the field into view, so the page goes back to the top first.
  if (mid) { await t.scroll(point.x, point.y, -(range + 80)); await scrollRest(t); }
  await t.scroll(point.x, point.y, mid ? Math.floor(range / 2) : Math.min(range, 400));
  await t.frames();
  await scrollRest(t);
  // A touch gesture does not end at a fixed place: a short page is scrolled until it is at its end, which is where
  // it is every time.
  for (let tries = 0; toEnd && tries < 6; ++tries) {
    const left = await t.js(`(() => { const m = document.querySelector('main'); return m.scrollHeight - m.clientHeight - m.scrollTop; })()`);
    if (left <= 1) break;
    await t.scroll(point.x, point.y, Math.ceil(left) + 60);
    await scrollRest(t);
  }
  if (toEnd) assert.ok(await t.js(`(() => { const m = document.querySelector('main'); return m.scrollHeight - m.clientHeight - m.scrollTop <= 1; })()`), 'the page was scrolled to its end');
  const field = typeof focus === 'number' ? focus : 0;
  const before = {page: await t.js(`document.querySelector('main').scrollTop`), top: await t.js(focus === 'title' ? `${titleInput}.getBoundingClientRect().top` : textareaTop(field)), height: await t.js(fieldHeight(field))};
  await t.pass(held); await t.unhold(rule);
  for (let i = 0; i < fieldCount; ++i) await waitForEditor(t, i);
  await t.frames();
  await scrollRest(t);
  const after = {page: await t.js(`document.querySelector('main').scrollTop`), top: await t.js(focus === 'title' ? `${titleInput}.getBoundingClientRect().top` : textareaTop(field)), height: await t.js(fieldHeight(field))};
  return {range, before, after, rangeAfter: await t.js(`(() => { const m = document.querySelector('main'); return m.scrollHeight - m.clientHeight; })()`)};
}
const textareaTop = i => `(() => { const t = ${textareaOf(i)}; const h = t.nextElementSibling; return (getComputedStyle(t).display === 'none' && h ? h : t).getBoundingClientRect().top; })()`;
const fieldHeight = i => `(() => { const t = ${textareaOf(i)}; const h = t.nextElementSibling; return (getComputedStyle(t).display === 'none' && h ? h : t).getBoundingClientRect().height; })()`;
const scrollVariants = [[1280, false], [390, true]];
// What a mid-page case needs: a range of at least MID_MIN_RANGE, and above the middle of it room for the largest shift it must detect
// (the shift of the field when the editor mounts: 13 px with a mouse, 18 px with touch, as measured on the unrepaired editor).
const MID_MIN_RANGE = 60, MID_SHIFT = 18;
for (const [width, touch] of scrollVariants) {
  for (const focus of ['title', 0, null]) {
    await check(`mount.page-scroll-is-kept-when-editors-mount.item-edit-page.focus-${focus === null ? 'nowhere' : focus === 'title' ? 'title' : 'editor'}.${width}px.${variant(touch)}`, async () => {
      const t = await openTab({origin: origins.editor, width, touch, label: 'scroll item edit'});
      const {range, before, after} = await scrollCase(t, `/items/${T1}/edit`, focus, {fieldCount: 1, toEnd: true});
      const bad = collect();
      // v1.3 (§10.2 editor pages): from 900 px the page is as tall as the window and the window does not scroll.
      if (width >= 900) bad.eq(range, 0, 'the window does not scroll from 900 px');
      else bad.ok(range > 10, `the page scrolls (range ${range})`);
      bad.ok(Math.abs(after.page - before.page) <= 1, `the page was scrolled to ${before.page} and is at ${after.page} after the editor mounted`);
      bad.ok(Math.abs(after.top - before.top) <= 1, `the field was ${before.top} px from the top of the viewport and is ${after.top} px after the mount`);
      bad.done();
    });
  }
  // Mid-page: a real gesture to about half of the range, the position read after rest as the "before". The end of the page
  // clamps a shift; here the page can still move.
  // The item edit page's range is 23 px at 1280 (10 px after the mount): too small for a mid-page position there.
  if (width < 900) for (const focus of ['title', 0, null]) {
    await check(`mount.page-scroll-is-kept-when-editors-mount.item-edit-page.mid-page.focus-${focus === null ? 'nowhere' : focus === 'title' ? 'title' : 'editor'}.${width}px.${variant(touch)}`, async () => {
      const t = await openTab({origin: origins.editor, width, touch, label: 'scroll item edit mid'});
      const {range, before, after, rangeAfter} = await scrollCase(t, `/items/${T1}/edit`, focus, {fieldCount: 1, mid: true});
      const bad = collect();
      bad.ok(range >= MID_MIN_RANGE, `the page scrolls far enough for a mid-page position (range ${range})`);
      bad.ok(before.page >= 20 && range - before.page >= 20, `the gesture left the page in the middle of its range (at ${before.page} of ${range})`);
      bad.ok(Math.abs(after.page - before.page) <= 1, `the page was scrolled to ${before.page} (range ${range}) and is at ${after.page} after the editor mounted (range ${rangeAfter})`);
      bad.ok(Math.abs(after.top - before.top) <= 1, `the field was ${before.top} px from the top of the viewport and is ${after.top} px after the mount`);
      bad.done();
    });
  }
  for (const focus of [0, 1, null]) {
    await check(`mount.page-scroll-is-kept-when-editors-mount.workflow-form.focus-${focus === null ? 'nowhere' : focus === 0 ? 'first-field' : 'second-field'}.${width}px.${variant(touch)}`, async () => {
      const t = await openTab({origin: origins.editor, width, touch, label: 'scroll workflow'});
      const {range, before, after, rangeAfter} = await scrollCase(t, '/workflows/onboarding', focus, {fieldCount: 2});
      const bad = collect();
      bad.ok(range > 200, `the page scrolls (range ${range})`);
      bad.ok(Math.abs(after.page - before.page) <= 1, `the page was scrolled to ${before.page} and is at ${after.page} after the editors mounted (range ${range} before, ${rangeAfter} after; field ${before.height} px high before, ${after.height} px after)`);
      bad.ok(Math.abs(after.top - before.top) <= 1, `the field was ${before.top} px from the top of the viewport and is ${after.top} px after the mount`);
      bad.done();
    });
  }
  await check(`mount.page-scroll-is-kept-when-the-editor-switch-is-turned-off-and-on.${width}px.${variant(touch)}`, async () => {
    const t = await openTab({origin: origins.editor, width, touch, label: 'scroll switch'});
    await t.go('/board');
    await setPrefs(t, {rich: 'on', vim: 'off', preview: 'off'});
    await t.go('/workflows/onboarding');
    await waitForEditor(t, 0); await waitForEditor(t, 1);
    await openAround(t, textareaOf(1));
    const range = await t.js(`(() => { const m = document.querySelector('main'); return m.scrollHeight - m.clientHeight; })()`);
    const point = await t.js(`(() => { const r = document.querySelector('main').getBoundingClientRect(); return {x: r.x + 6, y: r.y + 120}; })()`);
    await t.scroll(point.x, point.y, Math.min(range, 500));
    await t.reveal(switchBtn('Editor', 1));
    await t.frames();
    const read = async () => (await scrollRest(t), {page: await t.js(`document.querySelector('main').scrollTop`), top: await t.js(textareaTop(1))});
    const start = await read();
    const bad = collect();
    bad.ok(range > 200, `the page scrolls (range ${range})`);
    await t.click(switchBtn('Editor', 1));
    await t.until(`!${mounted(1)}`, 'the editor is off'); await t.frames();
    const off = await read();
    bad.ok(Math.abs(off.page - start.page) <= 1 && Math.abs(off.top - start.top) <= 1, `turned off: page ${start.page} → ${off.page}, field top ${start.top} → ${off.top}`);
    await t.click(switchBtn('Editor', 1));
    await t.until(mounted(1), 'the editor is on again'); await t.frames();
    const on = await read();
    bad.ok(Math.abs(on.page - start.page) <= 1 && Math.abs(on.top - start.top) <= 1, `turned on again: page ${start.page} → ${on.page}, field top ${start.top} → ${on.top}`);
    bad.done();
  });
}

// WP-142 (§10.3 "Look": at least as high as the textarea's box with its rows): a mounted editor is as high as the textarea
// it replaces. On the workflow form it keeps the rows; the stage text page is the editor page's layout (§10.2 "Other
// pages"), whose pane the editor fills from 900 px, which is higher still.
for (const [page, path] of [['workflow-form', '/workflows/onboarding'], ['stage-text', `/items/${T1}/stages/s20001/text`]]) {
  for (const [width, touch] of [[1280, false], [390, true]]) {
    await check(`editor.box-keeps-the-textarea-rows.${page}.${width}px.${variant(touch)}`, async () => {
      const t = await openTab({origin: origins.editor, width, touch, label: 'editor box'});
      await t.go('/board');
      await setPrefs(t, {rich: 'on', vim: 'off', preview: 'off'});
      const rule = await t.hold('/static/editor.js');
      await t.go(path, 0);
      const held = await t.next('/static/editor.js');
      await t.until(`${switchesOf()} != null`, 'the glue waits for the bundle');
      await openAround(t, textareaOf(0));
      const rows = await t.js(fieldHeight(0));
      await t.pass(held); await t.unhold(rule);
      await waitForEditor(t, 0);
      await t.frames();
      const mountedHeight = await t.js(fieldHeight(0));
      assert.ok(rows > 100 && mountedHeight >= rows - 1, `the textarea with its rows is ${rows} px high and the editor that replaced it ${mountedHeight} px`);
    });
  }
}

// Recorded, not judged: the scroll range of the item edit page before the editor mounts and after, at each width.
for (const [width, touch] of [[1280, false], [390, true], [320, true]]) {
  await check(`mount.page-scroll.item-edit-page.range-recorded.${width}px.${variant(touch)}`, async () => {
    const t = await openTab({origin: origins.editor, width, touch, label: 'scroll range'});
    const {range, rangeAfter} = await scrollCase(t, `/items/${T1}/edit`, null, {fieldCount: 1, mid: true});
    console.log(`NOTE item edit page at ${width}x${t.height}: scroll range ${range} px before the editor mounts, ${rangeAfter} px after`);
    const bad = collect();
    if (width < 900) bad.ok(range >= MID_MIN_RANGE && range - Math.floor(range / 2) >= MID_SHIFT, `the range ${range} px (${rangeAfter} px after the mount) allows a mid-page case: at least ${MID_MIN_RANGE} px, and at least ${MID_SHIFT} px of it below the middle, where a shift of the field can show`);
    else bad.ok(range < MID_MIN_RANGE, `the range ${range} px (${rangeAfter} px after the mount) is too small for a mid-page case (under ${MID_MIN_RANGE} px), which is why there is none at ${width}px`);
    bad.done();
  });
}

// ================================================================ round 2: the CSP input matrix
// Each cell is one input on one selection in the rich editor of an item edit page: no security policy
// violation, no console error, and the stored text after Save is what the input must produce.
const CSP_BASE = 'one two three\nfour five six\nseven eight nine';
// Within a line the selection ends before a letter: Enter in CodeMirror drops the blank that follows the caret.
// Selections made in Insert mode (or with Vim off), as [from, to) of the text. Line 1 column 4 is offset 4.
const INSERT_RANGES = {none: [4, 4], 'within-a-line': [4, 6], 'across-lines-forward': [4, 18], 'across-lines-backward': [4, 18], 'whole-text': [0, CSP_BASE.length]};
// Selections made by Vim's visual mode (inclusive of the last character; `V` takes whole lines).
const VISUAL_RANGES = {'within-a-line': [4, 6], 'across-lines-forward': [4, 19], 'across-lines-backward': [4, 19], 'whole-text': [0, CSP_BASE.length]};
const LINE_RANGES = {'within-a-line': [0, 13], 'across-lines-forward': [0, 27], 'across-lines-backward': [0, 27], 'whole-text': [0, CSP_BASE.length]};
const swap = (range, text) => CSP_BASE.slice(0, range[0]) + text + CSP_BASE.slice(range[1]);
const CLIP = 'PASTE1\nPASTE2', MULTI = 'A1\nB2\nC3';
const SHIFT = 8;

const docStart = t => process.platform === 'darwin' ? t.key('ArrowUp', {mods: COMMAND, commands: ['moveToBeginningOfDocument']}) : t.key('Home', {mods: COMMAND});
// Real keys: the caret on line 1, column 4, then the selection of the cell.
async function insertSelection(t, selection) {
  if (selection === 'whole-text') { await t.selectAll(); return; }
  await docStart(t);
  await t.key('ArrowRight', {repeat: 4});
  if (selection === 'within-a-line') await t.key('ArrowRight', {mods: SHIFT, repeat: 2});
  if (selection === 'across-lines-forward') await t.key('ArrowDown', {mods: SHIFT});
  if (selection === 'across-lines-backward') { await t.key('ArrowDown'); await t.key('ArrowUp', {mods: SHIFT}); }
}
// Vim's visual mode, from Normal mode, with the same keys a user types.
async function visualSelection(t, selection) {
  await t.key('Escape');
  await t.type('gg0');
  if (selection === 'whole-text') { await t.type('VG'); return; }
  await t.type('llll');
  if (selection === 'within-a-line') await t.type('vl');
  if (selection === 'across-lines-forward') await t.type('vj');
  if (selection === 'across-lines-backward') await t.type('jvk');
}
const ime = async t => {
  for (const [text, n] of [['に', 1], ['にほ', 2], ['にほん', 3]]) await t.send('Input.imeSetComposition', {text, selectionStart: n, selectionEnd: n});
  await t.insert('にほん');
};
const writeClipboard = (t, text) => t.send('Runtime.evaluate', {expression: `navigator.clipboard.writeText(${j(text)})`, awaitPromise: true, userGesture: true});
const keyInputs = {
  char: {run: t => t.type('X'), expect: (r) => swap(r, 'X')},
  enter: {run: t => t.key('Enter'), expect: r => swap(r, '\n')},
  backspace: {run: t => t.key('Backspace'), expect: r => r[0] < r[1] ? swap(r, '') : CSP_BASE.slice(0, r[0] - 1) + CSP_BASE.slice(r[0])},
  delete: {run: t => t.key('Delete'), expect: r => r[0] < r[1] ? swap(r, '') : CSP_BASE.slice(0, r[0]) + CSP_BASE.slice(r[0] + 1)},
};
const bulkInputs = {
  'insertText-line': {run: t => t.insert('INS'), expect: r => swap(r, 'INS')},
  'insertText-lines': {run: t => t.insert(MULTI), expect: r => swap(r, MULTI)},
  'ime-composition': {run: ime, expect: r => swap(r, 'にほん')},
  paste: {run: t => t.chord('v', COMMAND, ['paste']), expect: r => swap(r, CLIP), clipboard: true},
  cut: {run: t => t.chord('x', COMMAND, ['cut']), expect: r => swap(r, ''), skip: sel => sel === 'none' && 'nothing is selected, so there is nothing to cut'},
  undo: {run: async t => { await t.insert(MULTI); await t.chord('z', COMMAND, ['undo']); }, expect: () => CSP_BASE},
  redo: {run: async t => { await t.insert(MULTI); await t.chord('z', COMMAND, ['undo']); await t.chord('z', COMMAND | SHIFT, ['redo']); }, expect: r => swap(r, MULTI)},
};
const errorsOf = new WeakMap();
async function cspTab(width, touch, vim) {
  const t = await openTab({origin: origins.csp, width, touch, label: `csp input ${vim}`});
  const errors = [];
  t.on('Log.entryAdded', p => { if (p.entry.level === 'error') errors.push(p.entry.text.slice(0, 160)); });
  t.on('Runtime.consoleAPICalled', p => { if (p.type === 'error') errors.push(`console.error ${j(p.args?.map(a => a.value ?? a.description))}`.slice(0, 160)); });
  errorsOf.set(t, errors);
  await t.go('/board');
  await setPrefs(t, {rich: 'on', vim, preview: 'off'});
  await cdp('Browser.grantPermissions', {origin: origins.csp, permissions: ['clipboardReadWrite', 'clipboardSanitizedWrite']}).catch(() => {});
  return t;
}
// One cell: a fresh note, the editor, the selection, the input, then Save.
async function cspCell(t, {selection, ranges, vim, input, clipboard, mode, expectOf}) {
  const id = take('csp');
  const errors = errorsOf.get(t);
  await t.go(`/items/${id}/edit`);
  await waitForEditor(t);
  const loggedBefore = t.violations.length, reportedBefore = (await t.csp()).reported.length;
  const errorsBefore = errors.length, problemsBefore = t.problems.length;
  if (clipboard) await writeClipboard(t, CLIP);
  if (mode === 'visual') { await focusEditor(t, 0, {insert: false}); await visualSelection(t, selection); }
  else { await focusEditor(t); await insertSelection(t, selection); }
  await input(t);
  await t.frames();
  const seen = await t.csp();
  const violations = (t.violations.length - loggedBefore) + (seen.reported.length - reportedBefore);
  const shown = await t.js(`${textareaOf()}.value`);
  const bad = collect();
  bad.eq(violations, 0, `security policy violations (${j(t.violations.slice(loggedBefore).map(v => v.text.slice(0, 120)))} ${j(seen.reported.slice(reportedBefore))})`);
  bad.eq(errors.slice(errorsBefore).concat(t.problems.slice(problemsBefore).map(p => p.text?.slice(0, 120))), [], 'console errors');
  const expected = expectOf(ranges[selection]);
  bad.eq(shown, expected, 'the text of the form after the input');
  await t.submitted(() => t.click(saveOf(itemForm)), 'Save', 200);
  bad.eq(await poolBody('csp', id), expected, 'the stored text after Save');
  bad.done();
}
const cspVariants = [[1280, false], [390, true]];
for (const [width, touch] of cspVariants) {
  const suffix = `${width}px.${variant(touch)}`;
  for (const vim of ['off', 'on']) {
    const cells = [];
    for (const [name, spec] of Object.entries({...keyInputs, ...bulkInputs})) {
      for (const selection of Object.keys(INSERT_RANGES)) {
        const wholeWithVim = vim === 'on' && selection === 'whole-text';
        const skip = spec.skip?.(selection) || (wholeWithVim && name in keyInputs && `in Vim's visual mode ${name} is a command, not text input; the c, s and S cells cover it`);
        cells.push({name, selection, spec, skip, mode: wholeWithVim ? 'visual' : 'insert', ranges: wholeWithVim ? VISUAL_RANGES : INSERT_RANGES});
      }
    }
    if (vim === 'on') {
      for (const command of ['c', 's', 'S']) for (const selection of Object.keys(VISUAL_RANGES)) {
        cells.push({name: command, selection, mode: 'visual', ranges: command === 'S' ? LINE_RANGES : VISUAL_RANGES, skip: null,
          spec: {run: async t => { await t.type(command); await t.type('X'); await t.key('Escape'); }, expect: r => swap(r, 'X')}});
      }
      cells.push({name: 'dd-then-p', selection: 'none', mode: 'visual', ranges: {none: [0, 0]}, skip: null,
        spec: {run: async t => { await t.type('dd'); await t.type('p'); }, expect: () => 'four five six\none two three\nseven eight nine'}});
    }
    let tab = null;
    try {
      for (const c of cells) {
        const name = `csp-input.${c.name}.${c.selection}.vim-${vim}.${suffix}`;
        if (only && !only.test(name)) continue;
        if (c.skip) { console.log(`SKIP ${name}: ${c.skip}`); skipped.push(name); continue; }
        // The tab is kept for the cells of one group; every cell loads a fresh note in it.
        tab ??= await cspTab(width, touch, vim);
        await check(name, () => cspCell(tab, {selection: c.selection, ranges: c.ranges, vim, input: c.spec.run, clipboard: c.spec.clipboard, mode: c.mode, expectOf: c.spec.expect}));
      }
    } finally { await tab?.close(); }
  }
}

// ================================================================ round 3: soft keys, IME, clipboard and Visual S in Vim
// Every check runs on fresh notes of the `csp` group (three lines, "one two three" first) in the rich editor, Vim on,
// and asserts: no security policy violation, no console error, and a stored text that is what the keys must give.
// Selections are always made with hardware keys (or a real mouse drag); only the keys under test are soft keys.

// What an Android keyboard sends for a key it does not compose: rawKeyDown Unidentified/229, insertText, keyUp 229.
const softKey = async (t, ch) => {
  await t.send('Input.dispatchKeyEvent', {type: 'rawKeyDown', key: 'Unidentified', code: '', windowsVirtualKeyCode: 229});
  await t.insert(ch);
  await t.send('Input.dispatchKeyEvent', {type: 'keyUp', key: 'Unidentified', code: '', windowsVirtualKeyCode: 229});
};
const softType = async (t, text) => { for (const ch of text) await softKey(t, ch); };

async function openNote(t) {
  const id = take('csp');
  await t.go(`/items/${id}/edit`);
  await waitForEditor(t);
  const base = {log: t.violations.length, rep: (await t.csp()).reported.length, err: errorsOf.get(t).length, prob: t.problems.length};
  return {id, base};
}
// What the page showed on the way: security policy violations and console errors since the note opened.
async function noise(t, {base}) {
  const seen = await t.csp();
  const out = [];
  const violations = (t.violations.length - base.log) + (seen.reported.length - base.rep);
  if (violations) out.push(`${violations} security policy violation(s) ${j(t.violations.slice(base.log).map(x => x.text.slice(0, 100)))} ${j(seen.reported.slice(base.rep))}`);
  const errors = errorsOf.get(t).slice(base.err).concat(t.problems.slice(base.prob).map(p => String(p.text).slice(0, 100)));
  if (errors.length) out.push(`console errors ${j(errors)}`);
  return out;
}
const formText = t => t.js(`${textareaOf()}.value`);
const panelOf = t => t.js(vimPanel());
async function saveNote(t, id) {
  await t.submitted(() => t.click(saveOf(itemForm)), 'Save', 200);
  return poolBody('csp', id);
}

// A real mouse drag from (line, column) to (line, column) of the editor text.
const textPoint = (line, col) => `(() => { const l = ${cmRoot(0)}.querySelectorAll('.cm-line')[${line}]; const n = l.firstChild; const r = document.createRange();
  r.setStart(n, ${col}); r.setEnd(n, ${col + 1}); const b = r.getBoundingClientRect(); return {x: b.left + 1, y: b.top + b.height / 2}; })()`;
async function mouseDrag(t, from, to) {
  const a = await t.js(textPoint(...from)), b = await t.js(textPoint(...to));
  await t.send('Input.dispatchMouseEvent', {type: 'mouseMoved', x: a.x, y: a.y});
  await t.send('Input.dispatchMouseEvent', {type: 'mousePressed', x: a.x, y: a.y, button: 'left', buttons: 1, clickCount: 1});
  for (let i = 1; i <= 8; ++i) await t.send('Input.dispatchMouseEvent', {type: 'mouseMoved', x: a.x + (b.x - a.x) * i / 8, y: a.y + (b.y - a.y) * i / 8, button: 'left', buttons: 1});
  await t.send('Input.dispatchMouseEvent', {type: 'mouseReleased', x: b.x, y: b.y, button: 'left', buttons: 0, clickCount: 1});
  await t.frames();
}
// From Normal mode: the caret at line 1, column 4, then the selection.
async function selectVim(t, sel) {
  await t.key('Escape'); await t.type('gg0');
  if (sel === 'vj') await t.type('llllvj');
  else if (sel === 'Vj') await t.type('Vj');
  else if (sel === 'ggVG') await t.type('VG');
  else if (sel === 'mouse-drag') await mouseDrag(t, [0, 4], [1, 4]);
  else if (sel === 'v-within') await t.type('llllvl');
  else if (sel === 'v-across') await t.type('llllvj');
  else if (sel === 'V-one-line') await t.type('V');
  else if (sel === 'V-last-line') await t.type('GV');
  else if (sel === 'caret') await t.type('lllll');
  else if (sel === 'col4') await t.type('llll');
  await t.frames();
}
const vimTab = async (width, touch) => cspTab(width, touch, 'on');
const vimVariants = [[1280, false], [390, true]];
const suffixOf = (width, touch) => `${width}px.${variant(touch)}`;

// ---- 1. keys sent as soft-keyboard keys give what the same hardware keys give
const SOFT_KEYS = {'>': {keys: '>'}, '~': {keys: '~'}, J: {keys: 'J'}, d: {keys: 'd'}, y: {keys: 'y'}, c: {keys: 'cX', esc: true}};
async function keyRun(t, how, sel, {keys, esc}) {
  const {id, base} = await openNote(t);
  await focusEditor(t, 0, {insert: false});
  await selectVim(t, sel);
  if (how === 'soft') await softType(t, keys); else await t.type(keys);
  if (esc) await t.key('Escape');
  await t.frames();
  const shown = await formText(t), mode = await panelOf(t), dirty = await noise(t, {base});
  return {shown, mode, dirty, stored: await saveNote(t, id)};
}
for (const [width, touch] of vimVariants) {
  const suffix = suffixOf(width, touch);
  const names = [];
  for (const [key, spec] of Object.entries(SOFT_KEYS)) for (const sel of ['vj', 'Vj', 'ggVG', 'mouse-drag']) names.push({name: `vim-soft-key.${key}.${sel}.${suffix}`, sel, spec});
  for (const [key, keys] of [['3x', '3x'], ['dd', 'dd']]) names.push({name: `vim-soft-key.normal.${key}.${suffix}`, sel: 'col4', spec: {keys}});
  let tab = null;
  try {
    for (const {name, sel, spec} of names) {
      if (only && !only.test(name)) continue;
      tab ??= await vimTab(width, touch);
      await check(name, async () => {
        const hard = await keyRun(tab, 'hard', sel, spec);
        const soft = await keyRun(tab, 'soft', sel, spec);
        const bad = collect();
        if (name.includes('.y.')) bad.eq(hard.stored, CSP_BASE, 'oracle: hardware y changes nothing');
        else bad.ok(hard.stored !== CSP_BASE, 'oracle: the hardware keys changed the text, so that the comparison is not between two untouched texts');
        bad.eq(soft.stored, hard.stored, `the stored text after soft keys against hardware keys (hardware gave ${j(hard.stored)})`);
        bad.eq(soft.shown, hard.shown, 'the text of the form before Save, soft keys against hardware keys');
        bad.eq(soft.mode, hard.mode, 'the mode shown after the keys, soft keys against hardware keys');
        bad.eq(soft.stored, soft.shown, 'the stored text equals the form');
        bad.eq(soft.dirty, [], 'soft keys: security policy violations and console errors');
        bad.eq(hard.dirty, [], 'hardware keys: security policy violations and console errors');
        bad.done();
      });
    }
  } finally { await tab?.close(); }
}

// ---- 2. the command line, typed as soft keys
const EX_TYPED = TYPED;
async function exRun(t, how, command) {
  const {id, base} = await openNote(t);
  await focusEditor(t);
  await t.selectAll(); await t.type(EX_TYPED);
  await t.key('Escape');
  const old = await t.js('performance.timeOrigin');
  const sequence = `:${command}`;
  if (how === 'soft') { await softType(t, sequence); await softKey(t, '\n'); }
  else { await t.type(sequence); await t.key('Enter'); }
  const leaves = command !== 'q';
  if (leaves) await t.until(`performance.timeOrigin !== ${old} && document.readyState === 'complete'`, 'the page after the command', 3000).catch(() => {});
  else await t.until(`${vimPanel()}.includes('unsaved changes')`, 'vim refuses :q', 1500).catch(() => {});
  const page = (await t.page()).replace(id, ':id');
  const onEdit = page.endsWith('/edit');
  const shown = onEdit ? await formText(t) : null, panel = onEdit ? await panelOf(t) : null, dirty = onEdit ? await noise(t, {base}) : [];
  return {id, page, shown, panel, dirty, stored: await poolBody('csp', id)};
}
const EX_EXPECT = {
  w: {page: '/items/:id', stored: EX_TYPED}, wq: {page: '/items/:id', stored: EX_TYPED}, x: {page: '/items/:id', stored: EX_TYPED},
  q: {page: '/items/:id/edit', stored: CSP_BASE}, 'q!': {page: '/items/:id', stored: CSP_BASE},
};
for (const [width, touch] of vimVariants) {
  const suffix = suffixOf(width, touch);
  let tab = null;
  try {
    for (const command of ['w', 'wq', 'x', 'q', 'q!']) {
      const name = `vim-soft-key.command-line.${command}.${suffix}`;
      if (only && !only.test(name)) continue;
      tab ??= await vimTab(width, touch);
      await check(name, async () => {
        const hard = await exRun(tab, 'hard', command);
        const soft = await exRun(tab, 'soft', command);
        const want = EX_EXPECT[command];
        const bad = collect();
        bad.eq({page: soft.page, stored: soft.stored}, want, `soft keys: the page after :${command} and the stored text (what the hardware keys do in the vim.* checks; the form shows ${j(soft.shown)}, the panel ${j(soft.panel)})`);
        bad.eq({page: hard.page, stored: hard.stored}, want, `hardware keys: the page after :${command} and the stored text`);
        if (command === 'q') {
          bad.eq(soft.shown, EX_TYPED, 'the form keeps the typed text: no ":", no command letter and no added line break');
          bad.ok(/unsaved changes/.test(soft.panel ?? ''), `soft keys: :q is refused; the panel says ${j(soft.panel)}`);
          bad.ok(/unsaved changes/.test(hard.panel ?? ''), `hardware keys: :q is refused; the panel says ${j(hard.panel)}`);
        }
        bad.ok(!soft.stored.includes(':') && !(soft.shown ?? '').includes(':'), 'neither the stored text nor the form contains a ":" (the text has none of its own)');
        bad.eq(soft.dirty, [], 'soft keys: security policy violations and console errors');
        bad.eq(hard.dirty, [], 'hardware keys: security policy violations and console errors');
        bad.done();
      });
    }
  } finally { await tab?.close(); }
}
await check('vim-soft-key.enter-in-normal-mode-adds-no-line', async () => {
  const bad = collect();
  for (const [width, touch] of vimVariants) {
    const t = await vimTab(width, touch);
    try {
      const {id, base} = await openNote(t);
      await focusEditor(t, 0, {insert: false});
      await t.key('Escape'); await t.type('gg0ll');
      await softKey(t, '\n');
      await t.frames();
      const shown = await formText(t);
      bad.eq(shown, CSP_BASE, `${suffixOf(width, touch)}: the form after a soft Enter in Normal mode`);
      bad.eq(await noise(t, {base}), [], `${suffixOf(width, touch)}: security policy violations and console errors`);
      bad.eq(await saveNote(t, id), CSP_BASE, `${suffixOf(width, touch)}: the stored text`);
    } finally { await t.close(); }
  }
  bad.done();
});

// ---- 3. an IME composition that starts in Normal or Visual mode: Insert mode first, then the composition
const IME_STAGES = ['に', 'にほ', 'にほん'];
const processKey = (t, type, key = 'Process', vk = 229) => t.send('Input.dispatchKeyEvent', {type, key, code: key === 'Enter' ? 'Enter' : '', windowsVirtualKeyCode: vk});
const imeSet = (t, text) => t.send('Input.imeSetComposition', {text, selectionStart: text.length, selectionEnd: text.length});
const IME_COMMITS = {
  'three-compositions-then-insertText': async t => { for (const s of IME_STAGES) await imeSet(t, s); await t.insert('にほん'); },
  'process-229-then-keyup-enter': async t => {
    await processKey(t, 'rawKeyDown'); for (const s of IME_STAGES) await imeSet(t, s);
    await t.insert('にほん'); await processKey(t, 'keyUp', 'Enter', 13);
  },
  'keyed-romaji': async t => {
    for (const s of ['n', 'に', 'にh', 'にほ', 'にほn', 'にほん']) { await processKey(t, 'rawKeyDown'); await imeSet(t, s); await processKey(t, 'keyUp'); }
    await processKey(t, 'rawKeyDown'); await t.insert('にほん'); await processKey(t, 'keyUp', 'Enter', 13);
  },
  cancelled: async t => { for (const s of ['に', 'にほ']) await imeSet(t, s); await t.send('Input.imeSetComposition', {text: '', selectionStart: 0, selectionEnd: 0}); },
};
const IME_MODES = {
  'normal-caret-in-a-word': {sel: 'caret', range: [5, 5]},
  'v-within-a-line': {sel: 'v-within', range: [4, 6]},
  'v-across-lines': {sel: 'v-across', range: [4, 19]},
  'V-one-line': {sel: 'V-one-line', range: [0, 13]},
  ggVG: {sel: 'ggVG', range: [0, CSP_BASE.length]},
};
for (const [width, touch] of vimVariants) {
  const suffix = suffixOf(width, touch);
  let tab = null;
  try {
    for (const [mode, {sel, range}] of Object.entries(IME_MODES)) for (const [commit, run] of Object.entries(IME_COMMITS)) {
      const name = `vim-ime.${mode}.${commit}.${suffix}`;
      if (only && !only.test(name)) continue;
      tab ??= await vimTab(width, touch);
      await check(name, async () => {
        const t = tab;
        const {id, base} = await openNote(t);
        await focusEditor(t, 0, {insert: false});
        await selectVim(t, sel);
        await run(t);
        await t.frames();
        const shown = await formText(t), panel = await panelOf(t), dirty = await noise(t, {base});
        const stored = await saveNote(t, id);
        const bad = collect();
        if (commit === 'cancelled') bad.eq(shown, CSP_BASE.slice(0, range[0]) + CSP_BASE.slice(range[1]), 'a cancelled composition removes the selection and leaves no composed text');
        else {
          bad.eq(shown, CSP_BASE.slice(0, range[0]) + 'にほん' + CSP_BASE.slice(range[1]), 'the form: にほん exactly once, in place of the selection or at the caret');
          bad.eq(shown.split('にほん').length - 1, 1, 'にほん appears exactly once');
        }
        bad.eq(panel, '--INSERT--', 'the mode afterwards');
        bad.eq(stored, shown, 'the stored text equals the form');
        bad.eq(dirty, [], 'security policy violations and console errors');
        bad.done();
      });
    }
  } finally { await tab?.close(); }
}

// The control: the same four sequences typed in Insert mode, where the composition is handled by the editor as it is.
for (const [width, touch] of vimVariants) {
  const suffix = suffixOf(width, touch);
  let tab = null;
  try {
    for (const [commit, run] of Object.entries(IME_COMMITS)) {
      const name = `vim-ime.control.insert-mode.${commit}.${suffix}`;
      if (only && !only.test(name)) continue;
      tab ??= await vimTab(width, touch);
      await check(name, async () => {
        const t = tab;
        const {id, base} = await openNote(t);
        await focusEditor(t, 0, {insert: true});
        await docStart(t); await t.key('ArrowRight', {repeat: 5});
        await run(t); await t.frames();
        const shown = await formText(t), panel = await panelOf(t), dirty = await noise(t, {base});
        const stored = await saveNote(t, id);
        const bad = collect();
        if (commit === 'cancelled') bad.eq(shown, CSP_BASE, 'a cancelled composition leaves nothing');
        else bad.eq(shown, CSP_BASE.slice(0, 5) + 'にほん' + CSP_BASE.slice(5), 'Insert mode: にほん exactly once at the caret');
        bad.eq(panel, '--INSERT--', 'the mode afterwards');
        bad.eq(stored, shown, 'the stored text equals the form');
        bad.eq(dirty, [], 'security policy violations and console errors');
        bad.done();
      });
    }
  } finally { await tab?.close(); }
}

// ---- 4. paste and cut by the real key commands in Visual mode
// `range` is what the selection covers (for a linewise one up to the line's end, without its line break); `caret` says
// where Vim leaves the caret after a cut (`d`): the start of the removed text for `v`, the first non-blank character of
// the line now standing there for `V`.
const SELECTED = {
  'v-within-a-line': {sel: 'v-within', range: [4, 6], linewise: false},
  'v-across-lines': {sel: 'v-across', range: [4, 19], linewise: false},
  'V-one-line': {sel: 'V-one-line', range: [0, 13], linewise: true},
  'V-two-lines': {sel: 'Vj', range: [0, 27], linewise: true},
  'V-last-line': {sel: 'V-last-line', range: [28, CSP_BASE.length], linewise: true},
  ggVG: {sel: 'ggVG', range: [0, CSP_BASE.length], linewise: true},
};
const clipboardText = t => t.send('Runtime.evaluate', {expression: 'navigator.clipboard.readText()', awaitPromise: true, userGesture: true}).then(r => r.result?.value ?? `unreadable: ${j(r.exceptionDetails?.exception?.description?.slice(0, 80))}`);
const pasteOp = t => t.chord('v', COMMAND, ['paste']);
const cutOp = t => t.chord('x', COMMAND, ['cut']);
const dropAt = (text, i) => i === null || i >= text.length ? text : text.slice(0, i) + text.slice(i + 1);
// The text after the operation, and the text after one more `x` in Normal mode.
function afterOp(op, name) {
  const {range: [from, to], linewise} = SELECTED[name];
  if (op === 'paste') {
    const text = CSP_BASE.slice(0, from) + CLIP + CSP_BASE.slice(to);
    return {text, afterX: dropAt(text, from + CLIP.length - 1)};
  }
  let text, caret;
  if (!linewise) { text = CSP_BASE.slice(0, from) + CSP_BASE.slice(to); caret = from; }
  else if (name === 'ggVG') { text = ''; caret = null; }
  else if (to === CSP_BASE.length) { text = CSP_BASE.slice(0, from - 1); caret = text.lastIndexOf('\n') + 1; }
  else { text = CSP_BASE.slice(to + 1); caret = 0; }
  return {text, afterX: dropAt(text, caret)};
}
const countX = text => text.split('x').length - 1;
// `fast`: the key follows the operation at once, with no frame between (Vim leaves Visual mode in a timer).
async function clipRun(t, op, name, {fast = false} = {}) {
  const {id, base} = await openNote(t);
  await writeClipboard(t, op === 'paste' ? CLIP : 'SENTINEL');
  await focusEditor(t, 0, {insert: false});
  await selectVim(t, SELECTED[name].sel);
  await (op === 'paste' ? pasteOp : cutOp)(t);
  if (fast) return {id, base};
  await t.frames();
  return {id, base, shown: await formText(t)};
}
for (const [width, touch] of vimVariants) {
  const suffix = suffixOf(width, touch);
  let tab = null;
  try {
    for (const op of ['paste', 'cut']) for (const name of Object.keys(SELECTED)) {
      const check_name = `vim-clipboard.${op}.${name}.${suffix}`;
      if (only && !only.test(check_name)) continue;
      tab ??= await vimTab(width, touch);
      await check(check_name, async () => {
        const t = tab;
        const {text: want, afterX: wantX} = afterOp(op, name);
        const bad = collect();
        // A: the stored text, the clipboard after a cut, the noise
        const a = await clipRun(t, op, name);
        const dirty = await noise(t, a);
        const clip = op === 'cut' ? await clipboardText(t) : null;
        bad.eq(a.shown, want, `the form after ${op}`);
        if (op === 'cut') {
          const [from, to] = SELECTED[name].range;
          bad.eq((clip ?? '').replace(/\n$/, ''), CSP_BASE.slice(from, to).replace(/\n$/, ''), 'the clipboard after a cut holds the cut text');
        }
        bad.eq(await saveNote(t, a.id), want, `the stored text after ${op}`);
        bad.eq(dirty, [], 'security policy violations and console errors');
        // B: the mode and the caret afterwards, by behaviour: one x in Normal mode deletes the character under the caret
        const b = await clipRun(t, op, name);
        await t.type('x'); await t.frames();
        const afterX = await formText(t);
        bad.eq(b.shown, want, 'the form after the operation, before x');
        bad.eq(afterX, wantX, `the form after one x: the character under the caret is deleted (the caret is ${op === 'paste' ? 'on the last pasted character' : 'where d leaves it'})`);
        bad.eq(countX(afterX), countX(wantX), 'no x is typed into the text: the x characters are those the expected text holds (the x of "six")');
        // C: one u restores
        await clipRun(t, op, name);
        await t.type('u'); await t.frames();
        bad.eq(await formText(t), CSP_BASE, 'one u restores the text');
        // D: a cut followed by x with no frame between
        if (op === 'cut') {
          await clipRun(t, op, name, {fast: true});
          await t.type('x'); await t.frames();
          bad.eq(await formText(t), wantX, 'a cut followed at once by x (no frame between): the text after x');
        }
        bad.done();
      });
    }
  } finally { await tab?.close(); }
}

// ---- 5. S in every Visual mode changes the selected lines
const S_EXPECT = {
  'v-within': 'X\nfour five six\nseven eight nine', 'v-across': 'X\nseven eight nine',
  'V-one-line': 'X\nfour five six\nseven eight nine', 'V-all': 'X',
};
{
  let tab = null;
  try {
    for (const [name, want] of Object.entries(S_EXPECT)) {
      const check_name = `vim-visual.S.${name}`;
      if (only && !only.test(check_name)) continue;
      tab ??= await vimTab(1280, false);
      await check(check_name, async () => {
        const t = tab;
        const {id, base} = await openNote(t);
        await focusEditor(t, 0, {insert: false});
        await selectVim(t, name === 'V-all' ? 'ggVG' : name);
        await t.type('SX'); await t.key('Escape'); await t.frames();
        const shown = await formText(t), dirty = await noise(t, {base});
        const bad = collect();
        bad.eq(shown, want, 'the form after S, X and Esc');
        bad.eq(await saveNote(t, id), want, 'the stored text');
        bad.eq(dirty, [], 'security policy violations and console errors');
        bad.done();
      });
    }
  } finally { await tab?.close(); }
}

// ---- 6. Ctrl-Y (yank from the kill ring) over a selection, on macOS
// The kill ring is the browser's, filled by Ctrl-K in a native field: probing showed that Ctrl-K inside the editor
// deletes the text but leaves the ring empty (CodeMirror takes the deletion), so the ring is filled in the title field.
if (process.platform !== 'darwin') skipLine('csp-input.ctrl-y-yank.*', ['across-lines-forward', 'across-lines-backward', 'whole-text'].map(s => `csp-input.ctrl-y-yank.${s}.vim-off.1280px.mouse`), 'the kill ring is a macOS editing command (Ctrl-K, Ctrl-Y); this run is on ' + process.platform);
else {
  let tab = null;
  try {
    for (const selection of ['across-lines-forward', 'across-lines-backward', 'whole-text']) {
      const name = `csp-input.ctrl-y-yank.${selection}.vim-off.1280px.mouse`;
      if (only && !only.test(name)) continue;
      tab ??= await cspTab(1280, false, 'off');
      await check(name, async () => {
        const t = tab;
        const {id, base} = await openNote(t);
        await t.click(titleInput);
        await t.selectAll(); await t.type('keepkilled words');
        await t.key('Home'); await t.key('ArrowRight', {repeat: 4});
        await t.chord('k', 2, ['deleteToEndOfParagraph']);
        await t.frames();
        const bad = collect();
        bad.eq(await t.js(`${titleInput}.value`), 'keep', 'Ctrl-K cut "killed words" from the title field');
        await focusEditor(t);
        await insertSelection(t, selection);
        await t.chord('y', 2, ['yank']);
        await t.frames();
        const shown = await formText(t);
        bad.eq(shown, swap(INSERT_RANGES[selection], 'killed words'), 'the form after Ctrl-Y over the selection');
        bad.eq(await noise(t, {base}), [], 'security policy violations and console errors');
        bad.eq(await saveNote(t, id), shown, 'the stored text equals the form');
        bad.done();
      });
    }
  } finally { await tab?.close(); }
}

// ================================================================ round 4: a Save of an empty body
// A note whose whole body is deleted and saved: the answer is 200 and the stored body is empty. A Save that answers
// anything else shows its status, URL, the start of the answer and the posted fields in the message (`t.diagnose`).
{
  const cells = {
    'textarea-no-script': {script: false},
    'editor-vim-off': {vim: 'off', clear: async t => { await t.selectAll(); await t.key('Backspace'); }},
    'editor-vim-on-insert-mode': {vim: 'on', clear: async t => { await t.selectAll(); await t.key('Backspace'); }},
    'editor-vim-on-ggVGd': {vim: 'on', normal: true, clear: async t => { await selectVim(t, 'ggVG'); await t.type('d'); }},
  };
  for (const [name, cell] of Object.entries(cells)) {
    const check_name = `save.empty-body-is-stored.${name}.1280px.mouse`;
    if (only && !only.test(check_name)) continue;
    await check(check_name, async () => {
      const id = take('csp');
      let t;
      if (cell.script === false) t = await openTab({origin: origins.csp, width: 1280, script: false, label: 'empty body no script'});
      else t = await cspTab(1280, false, cell.vim);
      try {
        await t.go(`/items/${id}/edit`);
        const bad = collect();
        if (cell.script === false) {
          await t.click(textareaOf()); await t.selectAll(); await t.key('Backspace');
        } else {
          await waitForEditor(t);
          await focusEditor(t, 0, {insert: !cell.normal});
          await cell.clear(t);
        }
        await t.frames();
        bad.eq(await formText(t), '', 'the form shows an empty body before Save');
        await t.submitted(() => t.click(saveOf(itemForm)), 'Save of an empty body', 200);
        bad.eq(await poolBody('csp', id), '', 'the stored body is empty');
        bad.done();
      } finally { await t.close(); }
    });
  }
}

// ================================================================ round 4, item 5: the prompts, dead keys and Vim's keys outside Insert mode
// Every check runs on a fresh note of the `csp` group in the rich editor, Vim on, and asserts: no security policy
// violation, no console error, a mode that is shown exactly, and a text that is exact (the caret is probed by one `x`).

// ---- 1. the focus returns to the editor when a prompt closes
const focusOf = async t => {
  const state = await t.js(`(() => { const host = ${textareaOf()}.nextElementSibling, root = host.shadowRoot;
    return {host: document.activeElement === host, content: root.activeElement === root.querySelector('.cm-content')}; })()`);
  const where = await t.js(`(() => { const a = document.activeElement, i = a?.shadowRoot?.activeElement; return (a?.tagName ?? 'none') + (i ? ' > ' + i.tagName + '.' + i.className : ''); })()`);
  return {state, where};
};
const searchOpen = t => t.js(`!!${cmRoot(0)}?.querySelector('.cm-search')`);
const exHard = async (t, command) => { await t.type(command); await t.key('Enter'); };
const exSoft = async (t, command) => { await softType(t, command); await softKey(t, '\n'); };
const findThenEscape = enter => async t => {
  await t.chord('f', COMMAND);
  await t.until(`!!${cmRoot(0)}?.querySelector('.cm-search')`, 'the search panel opens', 2000);
  if (enter) await t.key('Enter');
  await t.key('Escape');
};
const SUBSTITUTED = CSP_BASE.replace('one', 'ONE');
const SUBSTITUTED_ALL = CSP_BASE.replace(/e/g, 'E');
// After :%s the caret is not decided here (the package leaves it on the last match): the cell goes to gg0 before it probes with x.
const FOCUS_CELLS = {
  'hard.ex-s': {run: t => exHard(t, ':s/one/ONE/'), want: SUBSTITUTED, caret: 0},
  'hard.ex-percent-s-g': {run: t => exHard(t, ':%s/e/E/g'), want: SUBSTITUTED_ALL, caret: 0, home: true},
  'hard.find-then-escape': {run: findThenEscape(false), want: CSP_BASE, caret: 4, find: true},
  'hard.find-enter-escape': {run: findThenEscape(true), want: CSP_BASE, caret: 4, find: true},
  'soft.ex-s': {run: t => exSoft(t, ':s/one/ONE/'), want: SUBSTITUTED, caret: 0},
  'soft.ex-percent-s-g': {run: t => exSoft(t, ':%s/e/E/g'), want: SUBSTITUTED_ALL, caret: 0, home: true},
};
for (const [width, touch] of vimVariants) {
  const suffix = suffixOf(width, touch);
  let tab = null;
  try {
    for (const [cell, spec] of Object.entries(FOCUS_CELLS)) {
      const name = `vim-focus.after-prompt.${cell}.${suffix}`;
      if (only && !only.test(name)) continue;
      tab ??= await vimTab(width, touch);
      await check(name, async () => {
        const t = tab;
        const {id, base} = await openNote(t);
        await focusEditor(t, 0, {insert: false});
        await selectVim(t, 'col4');
        await spec.run(t);
        await t.frames();
        const bad = collect();
        const {state, where} = await focusOf(t);
        bad.eq(state, {host: true, content: true}, `the editor's content has the focus after the prompt closed (the active element is ${where})`);
        if (spec.find) bad.ok(!(await searchOpen(t)), 'the search panel is closed');
        bad.eq(await formText(t), spec.want, 'the form after the prompt');
        if (spec.home) { await t.type('gg0'); await t.frames(); }
        await t.type('x'); await t.frames();
        bad.eq(await formText(t), dropAt(spec.want, spec.caret), `the form after ${spec.home ? 'gg0 and ' : ''}one x: the character under the caret is deleted`);
        await t.type('u'); await t.frames();
        bad.eq(await formText(t), spec.want, 'one u undoes the x and nothing else');
        bad.eq(await noise(t, {base}), [], 'security policy violations and console errors');
        bad.eq(await saveNote(t, id), spec.want, 'the stored text');
        bad.done();
      });
    }
  } finally { await tab?.close(); }
}

// ---- 2. a dead key is a key, not a composition
// Two models of the committing key, both from the same CDP calls up to it: rawKeyDown key "Dead" with keyCode 229 and the key's
// code (Shift for ~ and ^); Input.imeSetComposition with the accent; keyUp "Dead" 229. Then the key that commits:
//   keyed:   rawKeyDown with the key itself (' ' or the letter), keyCode 229; Input.insertText with the committed text; keyUp 229.
//   process: rawKeyDown with key "Process", keyCode 229; Input.insertText with the committed text; keyUp "Process" 229.
// The models give different texts on one build and neither is checked against a real layout, so no cell outside Insert mode
// asserts an exact text, a caret or an x: it asserts that the dead key did not start Insert mode, that the key acted (the
// Normal-mode ~ cells: the character at offset 4 is toggled), the noise and the store, and prints what the build did.
const DEAD = {'~': {code: 'Backquote', mods: 8}, '`': {code: 'Backquote', mods: 0}, '^': {code: 'Digit6', mods: 8}};
async function deadKey(t, model, accent, next, composed) {
  const {code, mods} = DEAD[accent];
  await t.send('Input.dispatchKeyEvent', {type: 'rawKeyDown', key: 'Dead', code, windowsVirtualKeyCode: 229, modifiers: mods});
  await t.send('Input.imeSetComposition', {text: accent, selectionStart: 1, selectionEnd: 1});
  await t.send('Input.dispatchKeyEvent', {type: 'keyUp', key: 'Dead', code, windowsVirtualKeyCode: 229, modifiers: mods});
  const key = model === 'process' ? 'Process' : next;
  const keyCode = model === 'process' ? '' : next === ' ' ? 'Space' : `Key${next.toUpperCase()}`;
  await t.send('Input.dispatchKeyEvent', {type: 'rawKeyDown', key, code: keyCode, windowsVirtualKeyCode: 229});
  await t.insert(composed ?? accent);
  await t.send('Input.dispatchKeyEvent', {type: 'keyUp', key, code: keyCode, windowsVirtualKeyCode: 229});
}
// What the editor's content element receives is recorded by a capture-phase listener installed before the keys.
const DEAD_EVENTS = ['keydown', 'keyup', 'compositionstart', 'compositionupdate', 'compositionend', 'beforeinput', 'input'];
const recordEvents = t => t.js(`(() => { const c = ${cmContent(0)}; window.__deadSeen = [];
  if (c.__deadRecorder) return; c.__deadRecorder = true;
  for (const type of ${j(DEAD_EVENTS)}) c.addEventListener(type, e => window.__deadSeen.push(
    type === 'keydown' || type === 'keyup' ? type + ':' + e.key + ':' + e.keyCode : type === 'compositionupdate' ? type + ':' + e.data : type.startsWith('composition') ? type : type + ':' + e.inputType + ':' + e.data), true); })()`);
const recorded = t => t.js('window.__deadSeen');
// Measured on Chrome 159.0.8154.108 (CDP) in both widths, on the editor of this branch and on the repaired one (the two give the same events), for
// the ~, ^ and ` cells in Normal mode and in Visual mode (the data of compositionstart is the selected text, so it is not recorded):
//   keyed:   keydown Dead 229, compositionstart, compositionupdate ACCENT, beforeinput insertCompositionText ACCENT, input insertCompositionText ACCENT,
//            compositionend, keyup Dead 229, keydown " " 229, beforeinput insertText ACCENT, input insertText ACCENT, keyup " " 229
//   process: the same, with keydown "Process" 229 for the committing key, a compositionend after the input of insertText, and keyup "Process" 229.
// The texts differ between the models and are not asserted; the events are what the editor's content received, so they are true only when
// both keys reached it. Nothing differed between the widths or between the two editors.
const deadSequence = (model, accent) => [
  'keydown:Dead:229', 'compositionstart', `compositionupdate:${accent}`, `beforeinput:insertCompositionText:${accent}`,
  `input:insertCompositionText:${accent}`, 'compositionend', 'keyup:Dead:229',
  ...(model === 'process'
    ? ['keydown:Process:229', `beforeinput:insertText:${accent}`, `input:insertText:${accent}`, 'compositionend', 'keyup:Process:229']
    : ['keydown: :229', `beforeinput:insertText:${accent}`, `input:insertText:${accent}`, 'keyup: :229']),
];
// WP-142: on the v1.3 pages the same build dispatches each compositionend just before the input that follows its
// beforeinput (on e24ac35, just after it); the text, mode, focus and store are the same. Neither order is a contract
// point, so a compositionend directly before an input is read as if it came after that input, and nothing else moves.
const endAfterInput = seen => {
  const out = [...seen];
  for (let i = 0; i + 1 < out.length; ++i) {
    if (out[i] === 'compositionend' && out[i + 1].startsWith('input:')) { [out[i], out[i + 1]] = [out[i + 1], out[i]]; ++i; }
  }
  return out;
};
const IN_EDITOR = {host: true, content: true};
const DEAD_CELLS = [
  {name: 'tilde-then-space.normal-mode', sel: 'col4', accent: '~', toggled: true},
  {name: 'tilde-then-space.visual-selection', sel: 'v-within', accent: '~'},
  {name: 'circumflex-then-space.normal-mode', sel: 'col4', accent: '^'},
  {name: 'backtick-then-space.normal-mode', sel: 'col4', accent: '`'},
];
for (const [width, touch] of vimVariants) {
  const suffix = suffixOf(width, touch);
  let tab = null;
  try {
    for (const model of ['keyed', 'process']) {
      for (const cell of DEAD_CELLS) {
        const name = `vim-dead-key.${cell.name}.${model}.${suffix}`;
        if (only && !only.test(name)) continue;
        tab ??= await vimTab(width, touch);
        await check(name, async () => {
          const t = tab;
          const {id, base} = await openNote(t);
          await focusEditor(t, 0, {insert: false});
          await selectVim(t, cell.sel);
          await recordEvents(t);
          const focusBefore = (await focusOf(t)).state;
          await deadKey(t, model, cell.accent, ' ');
          await t.frames();
          const focusAfter = (await focusOf(t)).state, seen = await recorded(t);
          const mode = await panelOf(t), shown = await formText(t);
          console.log(`NOTE vim-dead-key ${cell.name} ${model} ${suffix}: text ${j(shown)}, mode ${j(mode)}, events ${j(seen)}`);
          const bad = collect();
          bad.eq(focusBefore, IN_EDITOR, 'before the dead key the focus is inside the editor\'s content');
          bad.eq(endAfterInput(seen), deadSequence(model, cell.accent), `the editor's content received the dead key and the committing key of the ${model} model, in this order (the sequence was measured on Chrome 159.0.8154.108; this run is on ${browserProduct}; as received: ${j(seen)})`);
          bad.eq(focusAfter, IN_EDITOR, 'after the committing key the focus is inside the editor\'s content');
          bad.ok(mode !== '--INSERT--', `the dead key's composition did not start Insert mode (the mode shown is ${j(mode)})`);
          if (cell.toggled) bad.eq(shown[4], 'T', `the key acted: the character the caret stood on (offset 4) is toggled (the form shows ${j(shown)})`);
          bad.eq(await noise(t, {base}), [], 'security policy violations and console errors');
          bad.eq(await saveNote(t, id), shown, 'the stored text equals the form');
          bad.done();
        });
      }
      const control = `vim-dead-key.control.insert-mode-composes-circumflex-e.${model}.${suffix}`;
      if (only && !only.test(control)) continue;
      tab ??= await vimTab(width, touch);
      await check(control, async () => {
        const t = tab;
        const {id, base} = await openNote(t);
        await focusEditor(t, 0, {insert: false});
        await selectVim(t, 'col4');
        await t.type('i');
        await deadKey(t, model, '^', 'e', 'ê');
        await t.frames();
        const bad = collect();
        bad.eq(await panelOf(t), '--INSERT--', 'the mode shown afterwards');
        bad.eq(await formText(t), CSP_BASE.slice(0, 4) + 'ê' + CSP_BASE.slice(4), 'the form: ^ then e composes ê');
        bad.eq(await noise(t, {base}), [], 'security policy violations and console errors');
        bad.eq(await saveNote(t, id), CSP_BASE.slice(0, 4) + 'ê' + CSP_BASE.slice(4), 'the stored text');
        bad.done();
      });
    }
  } finally { await tab?.close(); }
}

// ---- 3. a cut followed by a key at once gives what `d` followed by the same key gives
// The base is "one two three\nfour five six\nseven eight nine". `w` goes to "two" (offset 4).
//   wvj: v selects from "t" and j extends to the same column of line 2 (offset 18, the space after "four"); the cut removes
//        offsets 4..18, the caret stands at 4 on "f"; x removes that "f".
//   wvl: the selection is "tw" (offsets 4..5); the cut leaves "one o three", the caret on "o"; x removes it.
//   V:   the cut removes line 1 with its line break; the caret is on "f" of "four"; i, a and Esc type one "a" before it.
const AT_ONCE = {
  wvj: {keys: 'wvj', then: 'x', want: 'one ive six\nseven eight nine'},
  wvl: {keys: 'wvl', then: 'x', want: 'one  three\nfour five six\nseven eight nine'},
  V: {keys: 'V', then: 'ia', esc: true, want: 'afour five six\nseven eight nine'},
};
async function atOnce(t, spec) {
  const {id, base} = await openNote(t);
  await writeClipboard(t, 'SENTINEL');
  await focusEditor(t, 0, {insert: false});
  await t.key('Escape'); await t.type('gg0'); await t.type(spec.keys);
  await t.frames();
  await cutOp(t);
  await t.type(spec.then);
  if (spec.esc) await t.key('Escape');
  await t.frames();
  const shown = await formText(t), mode = await panelOf(t), dirty = await noise(t, {base});
  return {shown, mode, dirty, stored: await saveNote(t, id)};
}
for (const [width, touch] of vimVariants) {
  const suffix = suffixOf(width, touch);
  let tab = null;
  try {
    for (const [cell, spec] of Object.entries(AT_ONCE)) {
      const name = `vim-clipboard.cut.${cell}.then-key-at-once.${suffix}`;
      if (only && !only.test(name)) continue;
      tab ??= await vimTab(width, touch);
      await check(name, async () => {
        const t = tab;
        const viaCut = await atOnce(t, spec);
        const bad = collect();
        bad.eq(viaCut.shown, spec.want, `the form after a cut and "${spec.then}" at once`);
        bad.eq(viaCut.stored, spec.want, 'the stored text');
        bad.eq(viaCut.mode, '--NORMAL--', 'the mode shown afterwards');
        bad.eq(viaCut.dirty, [], 'security policy violations and console errors');
        bad.done();
      });
    }
  } finally { await tab?.close(); }
}

// ---- 4. Vim's keys outside Insert mode do not edit the text (hardware keys)
const KEY_CELLS = [
  {name: 'normal-mode.enter-moves-to-the-next-line-and-adds-no-line-break', sel: 'col4', run: t => t.key('Enter'), want: CSP_BASE, caret: 14},
  {name: 'normal-mode.backspace-moves-left-and-deletes-nothing', sel: 'col4', run: t => t.key('Backspace'), want: CSP_BASE, caret: 3},
  {name: 'visual-mode.backspace-changes-no-text', sel: 'v-within', run: t => t.key('Backspace'), want: CSP_BASE, mode: '--VISUAL--'},
  {name: 'visual-mode.enter-changes-no-text', sel: 'v-within', run: t => t.key('Enter'), want: CSP_BASE, mode: '--VISUAL--'},
  {name: 'control.insert-mode-enter-inserts-one-line-break', sel: 'col4', run: async t => { await t.type('i'); await t.key('Enter'); }, want: CSP_BASE.slice(0, 4) + '\n' + CSP_BASE.slice(4), mode: '--INSERT--'},
  {name: 'control.insert-mode-backspace-deletes-one-character', sel: 'col4', run: async t => { await t.type('i'); await t.key('Backspace'); }, want: CSP_BASE.slice(0, 3) + CSP_BASE.slice(4), mode: '--INSERT--'},
];
async function normalKeysRun(t, cell) {
  const {id, base} = await openNote(t);
  await focusEditor(t, 0, {insert: false});
  await selectVim(t, cell.sel);
  await cell.run(t);
  await t.frames();
  const bad = collect();
  bad.eq(await panelOf(t), cell.mode ?? '--NORMAL--', 'the mode shown afterwards');
  bad.eq(await formText(t), cell.want, 'the form');
  if (cell.caret !== undefined) {
    await t.type('x'); await t.frames();
    bad.eq(await formText(t), dropAt(cell.want, cell.caret), 'the form after one x: the caret is where the key left it');
  }
  const shown = await formText(t);
  bad.eq(await noise(t, {base}), [], 'security policy violations and console errors');
  bad.eq(await saveNote(t, id), shown, 'the stored text equals the form');
  bad.done();
}
for (const [width, touch] of vimVariants) {
  const suffix = suffixOf(width, touch);
  let tab = null;
  try {
    for (const cell of KEY_CELLS) {
      const name = `vim-normal-keys.${cell.name}.${suffix}`;
      if (only && !only.test(name)) continue;
      tab ??= await vimTab(width, touch);
      await check(name, () => normalKeysRun(tab, cell));
    }
  } finally { await tab?.close(); }
}
// macOS only: Ctrl-D and Ctrl-O are editing keys of the system there (delete forward; open a line)
if (process.platform !== 'darwin') skipLine('vim-normal-keys.mac.*', ['vim-normal-keys.mac.ctrl-d', 'vim-normal-keys.mac.ctrl-o'], 'Ctrl-D and Ctrl-O are macOS editing keys; this run is on ' + process.platform);
else {
  const MAC_CELLS = [
    {name: 'mac.ctrl-d', run: t => t.chord('d', 2, ['deleteForward'])},
    {name: 'mac.ctrl-o', run: t => t.chord('o', 2, ['insertNewline', 'moveBackward'])},
  ];
  let tab = null;
  try {
    for (const cell of MAC_CELLS) {
      const name = `vim-normal-keys.${cell.name}`;
      if (only && !only.test(name)) continue;
      tab ??= await vimTab(1280, false);
      await check(name, () => normalKeysRun(tab, {sel: 'col4', run: cell.run, want: CSP_BASE}));
    }
  } finally { await tab?.close(); }
}

// ================================================================ round 9: half-typed commands, and a composition over a block
// The decisions these cells assert (DESIGN.md §9 "Keys outside Insert mode" as the orchestrator stated them for round 9):
//  1. while a command waits for a character (r f F t T in Normal mode; r over a Visual selection) one of Backspace, Delete,
//     Enter, Ctrl-D, Ctrl-O cancels the command and does nothing else: no edit, nothing pending, the caret where it was;
//  2. while an operator is pending (d c y > g~, with a count, with a register) a key of the list that is not a motion
//     cancels the operator and does nothing else; Backspace is h, Ctrl-N is j, Ctrl-P is k;
//  3. a count alone is not a half-typed command: 3 then Delete is 3x;
//  4. a composition over a block selection enters Insert mode first, as c does, and a cancelled one leaves no composed text.
// "Nothing is pending" is shown the way a user sees it: the mode line says --NORMAL-- and nothing else, and the next x removes
// exactly the one character under the caret the command started from. Every text below is a literal computed by hand
// from the body and the keys, not read from a build, except those of the block cells (see BLOCK_WANT); the caret is read
// from the editor's own selection.
// Round 10 (the repair's §10.3, commit 7ab700c: "r then Enter is not vim's r<CR>; it cancels"): r then Enter is asserted like the
// other keys, in Normal mode and over a Visual selection, and over a block; a Visual selection stays selected in the mode it was
// (the mode line and the selected text before r are read in the same cell); and a command that is part-typed in another
// way (g, z, "a) is cancelled by Delete or Enter, which then do nothing else.

const caretJs = `(() => { const root = ${cmRoot(0)}; const s = root.getSelection ? root.getSelection() : getSelection();
  const lines = [...root.querySelectorAll('.cm-line')];
  const at = (node, off) => { let sum = 0; for (const l of lines) { if (l.contains(node)) { const r = document.createRange(); r.selectNodeContents(l); r.setEnd(node, off); return sum + r.toString().length; } sum += l.textContent.length + 1; } return null; };
  return {anchor: at(s.anchorNode, s.anchorOffset), focus: at(s.focusNode, s.focusOffset), text: s.toString()}; })()`;
// The caret as an offset into the text (anchor and focus agree in Normal mode); a pair when something is selected.
const caretOf = async t => { const c = await t.js(caretJs); return c.anchor === c.focus ? c.focus : [c.anchor, c.focus]; };
const offsetOf = (text, line, col) => text.split('\n').slice(0, line).reduce((n, l) => n + l.length + 1, 0) + col;

// The keys. Ctrl-D and Ctrl-O are editing keys of macOS (delete forward; open a line), as in `vim-normal-keys.mac.*`:
// the harness sends them with those editing commands, and they run on macOS only.
const PEND_KEYS = {
  enter: t => t.key('Enter'),
  // A soft keyboard's Enter: rawKeyDown Unidentified/229, insertText "\n", keyUp 229 (`softKey` of the soft-key cells).
  'soft-enter': t => softKey(t, '\n'),
  backspace: t => t.key('Backspace'),
  delete: t => t.key('Delete'),
  'ctrl-d': t => t.chord('d', 2, ['deleteForward']),
  'ctrl-o': t => t.chord('o', 2, ['insertNewline', 'moveBackward']),
  esc: t => t.key('Escape'),
  'ctrl-f': t => t.chord('f', 2),
  'ctrl-b': t => t.chord('b', 2),
  'ctrl-e': t => t.chord('e', 2),
  'ctrl-u': t => t.chord('u', 2),
  'ctrl-y': t => t.chord('y', 2),
  'ctrl-n': t => t.chord('n', 2),
  'ctrl-p': t => t.chord('p', 2),
};
const MAC_ONLY_KEYS = new Set(['ctrl-d', 'ctrl-o']);

// Forty lines, ten characters each with the line break: the scroll motions have lines to delete.
const LONG_BODY = Array.from({length: 40}, (_, i) => `L${String(i + 1).padStart(2, '0')} ab cd`).join('\n');
const LONG_CARET = offsetOf(LONG_BODY, 14, 4);   // line 15, column 4: the "a" of "L15 ab cd"

async function setBody(t, body) {
  await t.key('Escape'); await t.type('ggdG'); await t.type('i'); await t.type(body); await t.key('Escape'); await t.frames();
}

// One cell. `to` puts the caret where `start` says (`indentLine`: two blanks are first put in front of that line, so that its
// first non-blank character is not at column 0; `setup` is typed after `to`); `cmd` is typed; `key` is the key under test; then
// `want` is the text and `caret` the caret. `follow: 'x'`: the next x removes the character at `xAt` (default `start`: the one
// under the caret the command started from), then the changes are undone; `follow: 'put'` skips the x. `putKeys` (with `wantPut`)
// are typed after that, and put what a register holds. `follow: 'u'`: one u restores. `shows`: the command is shown as pending
// before the key comes (so that "the mode line is --NORMAL--" reads "nothing pending"). `again`: the mode line after typing
// the command a second time, after the follow-up, must be what it was the first time (the q probe: a q that stopped a recording
// would show something else). `visual`: `pre` selects (keys or a function), `mode` is the mode line before and after the
// command and the key, `selected` the selected text before it (when the cell knows it): the text is unchanged, the mode and the
// selection are the same as before; `d` after that (`visualD`) removes exactly the selection (so nothing was pending).
async function pendingRun(t, cell, name) {
  const {id, base} = await openNote(t);
  await focusEditor(t, 0, {insert: false});
  let body = cell.body ?? CSP_BASE;
  if (cell.body) await setBody(t, cell.body);
  if (cell.indentLine !== undefined) {
    await t.key('Escape'); await t.type('gg' + 'j'.repeat(cell.indentLine) + 'I'); await t.type('  '); await t.key('Escape');
    const lines = body.split('\n'); lines[cell.indentLine] = '  ' + lines[cell.indentLine]; body = lines.join('\n');
  }
  await t.key('Escape'); await t.type(cell.to); await t.frames();
  if (cell.setup) { await t.type(cell.setup); await t.frames(); }
  const seen = {text: await formText(t), start: await caretOf(t), mode: await panelOf(t)};
  if (cell.pre) { await (typeof cell.pre === 'string' ? t.type(cell.pre) : cell.pre(t)); await t.frames(); seen.preMode = await panelOf(t); seen.preSelection = (await t.js(caretJs)).text; }
  await t.type(cell.cmd); await t.frames();
  seen.pending = await panelOf(t);
  await PEND_KEYS[cell.key](t); await t.frames();
  seen.after = {text: await formText(t), caret: await caretOf(t), mode: await panelOf(t), selection: (await t.js(caretJs)).text};
  const want = cell.want ?? body;
  let undos = want !== body ? 1 : 0;
  if (cell.follow === 'x' || cell.follow === 'put') {
    if (cell.follow === 'x') { await t.type('x'); await t.frames(); seen.afterX = await formText(t); ++undos; }
    if (cell.putKeys) {
      const unchanged = seen.afterX ?? seen.after.text;
      await t.type(cell.putKeys); await t.frames();
      seen.afterPut = await formText(t);
      if (cell.putKeys2) {
        if (seen.afterPut !== unchanged) ++undos;
        await t.type(cell.putKeys2); await t.frames();
        seen.afterPut2 = await formText(t);
        if (seen.afterPut2 !== seen.afterPut) ++undos;
      } else if (seen.afterPut !== unchanged) ++undos;
    }
    if (cell.again) { await t.type(cell.cmd); await t.frames(); seen.again = await panelOf(t); await t.key('Escape'); await t.frames(); }
    await t.type('u'.repeat(undos)); await t.frames();
    seen.afterU = await formText(t);
  } else if (cell.follow === 'u') {
    await t.type('u'); await t.frames();
    seen.afterU = await formText(t);
  } else if (cell.visualD) {
    await t.type('d'); await t.frames();
    seen.afterD = {text: await formText(t), mode: await panelOf(t)};
    await t.type('u'); await t.frames();
    seen.afterU = await formText(t);
  }
  seen.modeEnd = await panelOf(t);
  const shown = await formText(t), dirty = await noise(t, {base});
  const exceptions = t.problems.slice(base.prob).filter(p => p.kind === 'exception').map(p => String(p.text).slice(0, 120));
  const stored = await saveNote(t, id);
  const bad = collect();
  bad.eq(seen.text, body, 'before the keys: the text');
  bad.eq(seen.start, cell.start, 'before the keys: the caret');
  bad.eq(seen.mode, '--NORMAL--', 'before the keys: the mode line');
  if (cell.shows) bad.ok(seen.pending !== '--NORMAL--', `${cell.cmd} is shown as pending before the key comes (the mode line says ${j(seen.pending)}), so that "nothing pending" below is a reading`);
  if (cell.visual) {
    bad.eq(seen.after.text, body, `after ${cell.cmd} and ${cell.key}: the text (the selection is not deleted and nothing is inserted)`);
    bad.eq(seen.preMode, cell.mode, `before ${cell.cmd}: the mode line`);
    if (cell.selected !== undefined) bad.eq(seen.preSelection, cell.selected, `before ${cell.cmd}: the selected text`);
    bad.ok(!/INSERT/.test(seen.after.mode), `after ${cell.cmd} and ${cell.key}: the mode is not Insert (the mode line says ${j(seen.after.mode)})`);
    bad.eq(seen.after.mode, cell.mode, `after ${cell.cmd} and ${cell.key}: the mode line is the Visual mode it was (a command that was cancelled leaves the selection)`);
    bad.eq(seen.after.selection, seen.preSelection, `after ${cell.cmd} and ${cell.key}: the selected text is the one from before ${cell.cmd}`);
    if (cell.visualD) {
      bad.eq(seen.afterD.text, cell.afterD, 'after d: exactly the selected text is removed (nothing was pending)');
      bad.eq(seen.afterD.mode, '--NORMAL--', 'after d: the mode line');
      bad.eq(seen.afterU, body, 'after u: the text of the start');
    }
  } else {
    bad.eq(seen.after.text, want, `after ${cell.cmd} and ${cell.key} (the command was ${j(seen.pending)} when the key came): the text`);
    bad.eq(seen.after.caret, cell.caret ?? cell.start, `after ${cell.cmd} and ${cell.key}: the caret`);
    bad.eq(seen.after.mode, '--NORMAL--', `after ${cell.cmd} and ${cell.key}: the mode line (nothing pending, not Insert)`);
    if (cell.follow === 'x') bad.eq(seen.afterX, dropAt(want, cell.xAt ?? cell.start), 'after one x: the character under the caret is removed, and only it');
    if (cell.putKeys) bad.eq(seen.afterPut, cell.wantPut, `after ${cell.putKeys}: ${cell.putWhy}`);
    if (cell.putKeys2) bad.eq(seen.afterPut2, cell.wantPut2, `after ${cell.putKeys2} as well: ${cell.putWhy2}`);
    if (cell.again) bad.eq(seen.again, seen.pending, `${cell.cmd} typed again is pending as it was the first time (a recording that had been started would have been stopped by it: the mode line would differ)`);
    if (cell.follow === 'x' || cell.follow === 'put' || cell.follow === 'u') bad.eq(seen.afterU, body, 'after u: the text of the start');
    if (!cell.yankEnd) bad.eq(seen.modeEnd, '--NORMAL--', 'at the end: the mode line');
  }
  bad.eq(exceptions, [], 'no page exception');
  bad.eq(dirty, [], 'security policy violations and console errors');
  bad.eq(stored, shown, 'the stored text equals the form');
  bad.done();
}

// The cells of one family for one variant; the macOS-only keys run in the first variant (1280 px, mouse) only, as the
// `vim-normal-keys.mac.*` cells do.
async function runPendingFamily(family, group, cells, skipReason) {
  for (const [width, touch] of vimVariants) {
    const suffix = suffixOf(width, touch);
    let tab = null;
    try {
      for (const cell of cells) {
        if (MAC_ONLY_KEYS.has(cell.key) && (process.platform !== 'darwin' || width !== 1280 || touch)) continue;
        const name = `vim-pending.${family}.${cell.label}.${suffix}`;
        if (only && !only.test(name)) continue;
        tab ??= await vimTab(width, touch);
        await check(name, () => (cell.run ?? pendingRun)(tab, cell, name));
      }
    } finally { await tab?.close(); }
  }
  const macCells = cells.filter(c => MAC_ONLY_KEYS.has(c.key));
  if (process.platform !== 'darwin' && macCells.length) skipLine(`vim-pending.${family}.* with ctrl-d or ctrl-o (${group})`, macCells.map(c => `vim-pending.${family}.${c.label}.${suffixOf(1280, false)}`), skipReason);
}
const MAC_REASON = 'Ctrl-D and Ctrl-O are macOS editing keys; this run is on ' + process.platform;

// ---- A. a character is awaited, Normal mode: the caret is at line 1, column 4 (the "t" of "two")
{
  const cells = [];
  for (const cmd of ['r', 'f', 'F', 't', 'T']) for (const key of ['backspace', 'delete', 'ctrl-d', 'ctrl-o']) cells.push({label: `${cmd}.${key}`, key, cmd, to: 'gg0llll', start: 4, follow: 'x'});
  for (const cmd of ['r', 'f', 'F', 't', 'T']) cells.push({label: `${cmd}.enter`, key: 'enter', cmd, to: 'gg0llll', start: 4, follow: 'x'});
  for (const cmd of ['r', 'f']) cells.push({label: `${cmd}.soft-enter`, key: 'soft-enter', cmd, to: 'gg0llll', start: 4, follow: 'x'});
  await runPendingFamily('literal', 'character awaited', cells, MAC_REASON);
}

// ---- B. Visual r: v over two characters ("tw", offsets 4 and 5) and V over the first line
{
  const cells = [];
  const visual = {
    v: {pre: 'vl', mode: '--VISUAL--', selected: 'tw'},
    V: {pre: 'V', mode: '--VISUAL LINE--'},
    block: {pre: async t => { await t.chord('v', 2); await t.type('jl'); }, mode: '--VISUAL BLOCK--'},
  };
  for (const [kind, v] of Object.entries(visual)) for (const key of ['backspace', 'delete', 'enter', 'soft-enter', 'ctrl-d', 'ctrl-o']) {
    if (kind === 'block' && !['enter', 'soft-enter', 'delete'].includes(key)) continue;
    cells.push({label: `visual-r.${kind}.${key}`, key, cmd: 'r', to: 'gg0llll', start: 4, visual: true, ...v});
  }
  await runPendingFamily('literal', 'visual r', cells, MAC_REASON);
}

// ---- C. an operator is pending: forty lines, the caret on line 15, column 4
{
  const op = (label, cmd, key) => ({label: `${label}.${key}`, key, cmd, body: LONG_BODY, to: 'gg14j0llll', start: LONG_CARET, follow: 'x'});
  const cells = [];
  for (const [label, cmd] of [['d', 'd'], ['c', 'c'], ['y', 'y'], ['shift-right', '>'], ['g-tilde', 'g~']]) for (const key of ['delete', 'ctrl-d']) cells.push(op(label, cmd, key));
  for (const key of ['enter', 'soft-enter', 'ctrl-f', 'ctrl-u', 'ctrl-o', 'ctrl-b', 'ctrl-e', 'ctrl-y']) cells.push(op('d', 'd', key));
  for (const key of ['delete', 'ctrl-d']) { cells.push(op('count-2-d', '2d', key)); cells.push(op('d-count-2', 'd2', key)); }
  cells.push(op('register-a-d', '"ad', 'delete'));
  await runPendingFamily('operator', 'operator pending', cells, MAC_REASON);
}

// ---- D. what must stay: the motions keep their meaning, and a count alone is not half-typed
{
  const cells = [
    {label: 'd.backspace-is-dh', key: 'backspace', cmd: 'd', to: 'gg0llll', start: 4, want: 'onetwo three\nfour five six\nseven eight nine', caret: 3, follow: 'u'},
    {label: 'd.ctrl-n-is-dj', key: 'ctrl-n', cmd: 'd', to: 'gg0llll', start: 4, want: 'seven eight nine', caret: 0, follow: 'u'},
    {label: 'd.ctrl-p-is-dk', key: 'ctrl-p', cmd: 'd', to: 'gg0jllll', start: 18, want: 'seven eight nine', caret: 0, follow: 'u'},
    {label: '3.delete-is-3x', key: 'delete', cmd: '3', to: 'gg0llll', start: 4, want: 'one  three\nfour five six\nseven eight nine', caret: 4, follow: 'u'},
    {label: '3d.backspace-is-3dh', key: 'backspace', cmd: '3d', to: 'gg0llll', start: 4, want: 'otwo three\nfour five six\nseven eight nine', caret: 1, follow: 'u'},
  ];
  await runPendingFamily('kept', 'kept', cells, MAC_REASON);
}

// ---- F. a command that is part-typed in another way (g, z, a register prefix)
// Round 11 (the orchestrator's rule, replacing the §10.3 sentence of 7ab700c for these three): g or z then a taken key cancels
// and does nothing else (kept cells); z then Enter is the package's z<CR> (the caret on the first non-blank of its line, no text
// change, nothing pending: the line starts with two blanks here, so that this is not column 0); "a is a complete register
// prefix, not a half-typed command: Delete is "ax (the character goes into a) and Enter is + (the next line's first non-blank,
// no text change, and the register prefix is used up by it).
{
  const cells = [];
  for (const [label, cmd] of [['g', 'g'], ['z', 'z']]) for (const key of ['delete', 'enter']) {
    if (label === 'z' && key === 'enter') continue;
    cells.push({label: `${label}.${key}`, key, cmd, to: 'gg0llll', start: 4, follow: 'x'});
  }
  cells.push({label: 'z.enter', key: 'enter', cmd: 'z', to: 'gg0llll', indentLine: 0, start: 4, caret: 2, xAt: 2, follow: 'x',
    putKeys: 'p', wantPut: '  noe two three\nfour five six\nseven eight nine', putWhy: 'the x went into the default register, so p puts the character it removed'});
  cells.push({label: 'register-a.delete', key: 'delete', cmd: '"a', to: 'gg0llll', start: 4, want: 'one wo three\nfour five six\nseven eight nine', caret: 4, follow: 'put',
    putKeys: '"ap', wantPut: 'one wto three\nfour five six\nseven eight nine', putWhy: 'Delete was "ax: the character it removed went into register a, and is put after the caret'});
  cells.push({label: 'register-a.enter', key: 'enter', cmd: '"a', to: 'gg0llll', indentLine: 1, start: 4, caret: 16, xAt: 16, follow: 'x',
    putKeys: '"ap', wantPut: 'one two three\n  our five six\nseven eight nine', putWhy: 'nothing is put: Enter was a motion that used the register prefix up, so the x did not go into register a'});
  await runPendingFamily('prefix', 'prefix', cells, MAC_REASON);
  // The control for the put above: the editor does keep a named register, so an x that went into it would have been put.
  for (const [width, touch] of vimVariants) {
    const name = `vim-pending.prefix.register-a.control-yank-then-put.${suffixOf(width, touch)}`;
    if (only && !only.test(name)) continue;
    const t = await vimTab(width, touch);
    try {
      await check(name, async () => {
        const {id, base} = await openNote(t);
        await focusEditor(t, 0, {insert: false});
        await t.key('Escape'); await t.type('gg0llll'); await t.frames();
        const start = await formText(t);
        await t.type('"ayl'); await t.frames();
        const yanked = await formText(t);
        await t.type('"ap'); await t.frames();
        const put = await formText(t), dirty = await noise(t, {base}), stored = await saveNote(t, id);
        const bad = collect();
        bad.eq(start, CSP_BASE, 'before the keys: the text');
        bad.eq(yanked, CSP_BASE, 'after "ayl: the text is unchanged');
        bad.eq(put, 'one ttwo three\nfour five six\nseven eight nine', 'after "ap: the yanked character is put after the caret (the register is readable by a put)');
        bad.eq(dirty, [], 'security policy violations and console errors');
        bad.eq(stored, put, 'the stored text equals the form');
        bad.done();
      });
    } finally { await t.close(); }
  }
}

// ---- G. a command that waits for a register name or a mark name (" @ q m ' `), round 11, point 1 of the orchestrator's rule:
// a taken key cancels it and does nothing else: no text change, no caret move, no register or mark set, no macro replayed, no
// recording started, nothing pending (the next x removes the character under the caret the command started from, into the
// default register: a p puts it), the mode line as before; in Visual mode the exact mode line and the same selection (d then
// removes exactly it).
{
  const put = 'p', putWhy = 'the x went into the default register, so p puts the character it removed (nothing else was pending)';
  const afterXPut = 'one wto three\nfour five six\nseven eight nine';
  const kinds = {
    quote: {cmd: '"'},
    at: {cmd: '@', setup: 'j$xuk0llll'},
    q: {cmd: 'q', again: true},
    m: {cmd: 'm'},
    apostrophe: {cmd: "'"},
    backtick: {cmd: '`'},
  };
  const cells = [];
  for (const [kind, k] of Object.entries(kinds)) for (const key of ['enter', 'delete', 'ctrl-d', 'soft-enter']) {
    cells.push({label: `${kind}.${key}`, key, to: 'gg0llll', start: 4, follow: 'x', shows: true, putKeys: put, wantPut: afterXPut, putWhy,
      putKeys2: '"-p', wantPut2: 'one wtto three\nfour five six\nseven eight nine', putWhy2: 'the small-delete register holds what the x removed, so the x was not routed to a register that a pending command had named (the character is put once more)', ...k});
  }
  // The register a cancelled `"` left selected would take the yank of the next command (a yank into the unnamed register does not set
  // register 0): yl then "0p puts the yanked character only when nothing was pending.
  for (const key of ['enter', 'delete', 'ctrl-d', 'soft-enter']) {
    cells.push({label: `quote.${key}.then-yank-reaches-register-0`, key, cmd: '"', to: 'gg0llll', start: 4, follow: 'put', shows: true, yankEnd: true,
      putKeys: 'yl"0p', wantPut: 'one ttwo three\nfour five six\nseven eight nine', putWhy: 'the yank of the next command went into register 0 (a register that the cancelled command had selected would have taken it)'});
  }
  for (const [kind, cmd, setup] of [['quote', '"', ''], ['at', '@', 'j$xuk0llll']]) for (const key of ['enter', 'delete']) {
    cells.push({label: `visual.${kind}.${key}`, key, cmd, to: 'gg0llll', start: 4, setup, pre: 'vl', mode: '--VISUAL--', selected: 'tw', visual: true, visualD: true,
      afterD: 'one o three\nfour five six\nseven eight nine'});
  }
  await runPendingFamily('name', 'name awaited', cells, MAC_REASON);
}

// ---- H. a cancel made while a macro is being recorded replays as a cancel (point 4): qa, the command, the key, x, q; then on
// another line @a. The typed keys deleted (or replaced) one character; the replay must do the same, one character on line 2.
// `esc` is the control: Escape cancels in the same place on every build, so the replay of it is what a replay must be.
async function macroRun(t, cell) {
  const {id, base} = await openNote(t);
  await focusEditor(t, 0, {insert: false});
  await t.key('Escape'); await t.type('gg0llll'); await t.frames();
  const seen = {text: await formText(t), start: await caretOf(t), mode: await panelOf(t)};
  await t.type('qa'); await t.frames();
  seen.recording = await panelOf(t);
  await t.type(cell.cmd); await t.frames();
  await PEND_KEYS[cell.key](t); await t.frames();
  seen.cancelled = {text: await formText(t), caret: await caretOf(t), mode: await panelOf(t)};
  await t.type('x'); await t.frames();
  seen.typed = {text: await formText(t), caret: await caretOf(t)};
  await t.type('q'); await t.frames();
  seen.stopped = await panelOf(t);
  await t.type('j0'); await t.frames();
  seen.line2 = await caretOf(t);
  await t.type('@a'); await t.frames();
  seen.replayed = {text: await formText(t), caret: await caretOf(t), mode: await panelOf(t)};
  const shown = seen.replayed.text, dirty = await noise(t, {base});
  const exceptions = t.problems.slice(base.prob).filter(p => p.kind === 'exception').map(p => String(p.text).slice(0, 120));
  const stored = await saveNote(t, id);
  const bad = collect();
  const once = dropAt(CSP_BASE, 4), line2 = once.indexOf('\n') + 1;
  bad.eq(seen.text, CSP_BASE, 'before the keys: the text');
  bad.eq(seen.start, 4, 'before the keys: the caret');
  bad.eq(seen.mode, '--NORMAL--', 'before the keys: the mode line');
  bad.ok(/recording/.test(seen.recording), `after qa the mode line says that a macro is being recorded (it says ${j(seen.recording)})`);
  bad.eq(seen.cancelled.text, CSP_BASE, `while recording, after ${cell.cmd} and ${cell.key}: the text`);
  bad.eq(seen.cancelled.caret, 4, `while recording, after ${cell.cmd} and ${cell.key}: the caret`);
  bad.eq(seen.typed.text, once, 'while recording, after x: one character is gone (the typed keys did what the rule says)');
  bad.ok(!/recording/.test(seen.stopped), `after q the recording has ended (the mode line says ${j(seen.stopped)})`);
  bad.eq(seen.line2, line2, 'before @a: the caret is at the start of line 2');
  bad.eq(seen.replayed.text, dropAt(once, line2), `after @a: exactly one character went on line 2, as the typed ${cell.cmd} ${cell.key} x did on line 1 (the replay of a cancel is a cancel)`);
  bad.eq(seen.replayed.caret, line2, 'after @a: the caret');
  bad.eq(seen.replayed.mode, '--NORMAL--', 'after @a: the mode line');
  bad.eq(exceptions, [], 'no page exception');
  bad.eq(dirty, [], 'security policy violations and console errors');
  bad.eq(stored, shown, 'the stored text equals the form');
  bad.done();
}
{
  const cells = [];
  for (const cmd of ['d', 'r']) for (const key of ['delete', 'ctrl-d', 'enter', 'ctrl-o', 'soft-enter', 'esc']) cells.push({label: `${cmd}.${key}`, key, cmd, run: macroRun});
  await runPendingFamily('macro', 'recorded cancel', cells, MAC_REASON);
}

// ---- I. controls for the readings of G. The register that the `at` cells fill holds the one character "x" (x then u on the x at the end of
// line 2: a yank leaves "1 lines yanked" in the mode line, a delete does not), so that a replay of it is one visible deletion and nothing else (the yank of a whole line replays as a page exception);
// a recording shows in the mode line (the `q` cells read it); and the small-delete register holds what an x removed (the `"-p` reading).
{
  const controls = [
    {label: 'at.control-replay-of-the-unnamed-register-shows', keys: '@"', want: dropAt(CSP_BASE, 4), why: 'after @" (the unnamed register named in full): the register was replayed as keys, one x, and the text lost the character under the caret'},
    {label: 'quote.control-x-then-small-delete-register-puts', keys: 'x"-p', want: 'one wto three\nfour five six\nseven eight nine', why: 'after x and "-p: the small-delete register holds the character the x removed, and it is put after the caret'},
  ];
  for (const [width, touch] of vimVariants) {
    for (const c of controls) {
      const name = `vim-pending.name.${c.label}.${suffixOf(width, touch)}`;
      if (only && !only.test(name)) continue;
      const t = await vimTab(width, touch);
      try {
        await check(name, async () => {
          const {id, base} = await openNote(t);
          await focusEditor(t, 0, {insert: false});
          await t.key('Escape'); await t.type('gg0llll'); await t.frames();
          await t.type('j$xuk0llll'); await t.frames();
          const yanked = await formText(t), caret = await caretOf(t);
          await t.type(c.keys); await t.frames();
          const result = await formText(t), dirty = await noise(t, {base});
          const exceptions = t.problems.slice(base.prob).filter(p => p.kind === 'exception').map(p => String(p.text).slice(0, 120));
          const stored = await saveNote(t, id);
          const bad = collect();
          bad.eq(yanked, CSP_BASE, 'after x and u on the x of line 2: the text is unchanged');
          bad.eq(caret, 4, 'after the yank and the moves: the caret');
          bad.eq(result, c.want, c.why);
          bad.eq(exceptions, [], 'no page exception');
          bad.eq(dirty, [], 'security policy violations and console errors');
          bad.eq(stored, result, 'the stored text equals the form');
          bad.done();
        });
      } finally { await t.close(); }
    }
  }
}

// ---- E. a composition over a block selection (Ctrl-V, then j and l: two lines, two columns)
const BLOCK_BODY = 'one two three\n  four five six\nseven eight nine';
const BLOCK_STAGES = ['に', 'にほ'], BLOCK_COMMIT = '日本';
const BLOCK_COMMITS = {
  'three-compositions-then-insertText': async t => { for (const s of BLOCK_STAGES) await imeSet(t, s); await t.insert(BLOCK_COMMIT); },
  'process-229-then-keyup-enter': async t => {
    await processKey(t, 'rawKeyDown'); for (const s of BLOCK_STAGES) await imeSet(t, s);
    await t.insert(BLOCK_COMMIT); await processKey(t, 'keyUp', 'Enter', 13);
  },
  'keyed-romaji': async t => {
    for (const s of ['n', 'に', 'にh', 'にほ']) { await processKey(t, 'rawKeyDown'); await imeSet(t, s); await processKey(t, 'keyUp'); }
    await processKey(t, 'rawKeyDown'); await t.insert(BLOCK_COMMIT); await processKey(t, 'keyUp', 'Enter', 13);
  },
  cancelled: IME_COMMITS.cancelled,
};
// What c over the block leaves, as the orchestrator's decision says to take it: measured with c (and the committed text
// typed) on 2c2f92b, and the same on the unrepaired editor. The typed text stands at the block's first character on its
// first line, line 2 keeps its own characters (c does not remove the block's part of the first line, on any build: my first
// hand-made reading, that it does, was wrong) and line 3 loses the block's two columns ("se"; "ve" from column 2). Each cell
// also asserts that the composition gives what c gives, measured on a second note in the same cell.
const BLOCK_WANT = {
  0: {committed: 'one two three\n日本  four five six\nven eight nine', cancelled: 'one two three\n  four five six\nven eight nine'},
  2: {committed: 'one two three\n  日本four five six\nsen eight nine', cancelled: 'one two three\n  four five six\nsen eight nine'},
};
// `how` is 'ime' (the commit under test) or 'c' (c, then the committed text typed, or nothing for a cancelled one).
async function blockRun(t, col, commit, how, {save}) {
  const {id, base} = await openNote(t);
  await focusEditor(t, 0, {insert: false});
  await t.key('Escape'); await t.type('ggj'); await t.type('I'); await t.type('  '); await t.key('Escape');
  await t.type('0' + 'l'.repeat(col));
  await t.frames();
  const before = await formText(t);
  await t.chord('v', 2); await t.type('jl'); await t.frames();
  const block = await panelOf(t);
  if (how === 'ime') await BLOCK_COMMITS[commit](t);
  else { await t.type('c'); if (commit !== 'cancelled') await t.insert(BLOCK_COMMIT); }
  await t.frames();
  const shown = await formText(t), panel = await panelOf(t), dirty = await noise(t, {base});
  return {before, block, shown, panel, dirty, stored: save ? await saveNote(t, id) : null};
}
for (const [width, touch] of vimVariants) {
  const suffix = suffixOf(width, touch);
  let tab = null;
  try {
    for (const col of [0, 2]) for (const commit of Object.keys(BLOCK_COMMITS)) {
      const name = `vim-ime.block-at-column-${col}.${commit}.${suffix}`;
      if (only && !only.test(name)) continue;
      tab ??= await vimTab(width, touch);
      await check(name, async () => {
        const t = tab;
        const kind = commit === 'cancelled' ? 'cancelled' : 'committed';
        const want = BLOCK_WANT[col][kind];
        const viaIme = await blockRun(t, col, commit, 'ime', {save: true});
        const viaC = await blockRun(t, col, commit, 'c', {save: false});
        const bad = collect();
        bad.eq(viaIme.before, BLOCK_BODY, 'before the keys: the text (line 2 starts with two spaces)');
        bad.ok(/BLOCK/.test(viaIme.block), `before the composition: the mode line shows a block (it says ${j(viaIme.block)})`);
        bad.eq(viaC.shown, want, `c ${kind === 'cancelled' ? 'alone' : 'and the committed text'} over the same block: the literal`);
        bad.eq(viaIme.shown, want, kind === 'cancelled' ? 'the form after a cancelled composition: what c alone leaves, and no composed text' : 'the form: what c and the committed text leave (the committed text once)');
        bad.eq(viaIme.shown, viaC.shown, 'the composition gives what c gives');
        bad.eq((viaIme.shown.match(/に/g) ?? []).length, 0, 'no stray first composed character (に) is left');
        bad.eq(viaIme.panel, '--INSERT--', 'the mode afterwards');
        bad.eq(viaIme.stored, viaIme.shown, 'the stored text equals the form');
        bad.eq(viaIme.dirty, [], 'security policy violations and console errors');
        bad.done();
      });
    }
  } finally { await tab?.close(); }
}

  // ================================================================ M10: what only a browser shows (WP-142)
  // These cells run on a store of their own (`m10`, a copy of `store-v12`); each puts back what it changed where a later
  // cell could see it. They prove the parts of §10.2 and §10.3 "v1.3" that no Rust test reaches: geometry, gestures and
  // the scripts' own behaviour.
  const m10Tab = (label, o = {}) => openTab({origin: origins.m10, width: 1280, label, ...o});
  const posts = (t, test) => t.requests.filter(r => r.method === 'POST' && (typeof test === 'string' ? r.path === test : test.test(r.path)));
  const fieldsOf = async (t, r) => new URLSearchParams(r.body ?? (await t.send('Network.getRequestPostData', {requestId: r.id}).then(x => x.postData, () => '')));
  const seen = expression => `!!(${expression})?.checkVisibility()`;
  // Scroll-free positions of the parts of a page: the sum of the offsets up to the root, so that a scroll of the
  // window, of `main` or of the board region does not count as a move.
  const placesOf = (t, selector) => t.js(`${qa(selector)}.map(e => { let x = 0, y = 0; for (let n = e; n; n = n.offsetParent) { x += n.offsetLeft; y += n.offsetTop; }
    return [e.dataset.card ?? e.dataset.columnHandle ?? e.textContent.trim().slice(0, 24), x, y, e.offsetWidth, e.offsetHeight]; })`);
  // A press, a move in steps and a release of the mouse: pointer events, not the HTML drag of the board.
  const pointerDrag = async (t, from, to) => {
    await t.send('Input.dispatchMouseEvent', {type: 'mouseMoved', x: from.x, y: from.y});
    await t.send('Input.dispatchMouseEvent', {type: 'mousePressed', x: from.x, y: from.y, button: 'left', buttons: 1, clickCount: 1});
    for (let i = 1; i <= 8; ++i) {
      await t.send('Input.dispatchMouseEvent', {type: 'mouseMoved', x: from.x + (to.x - from.x) * i / 8, y: from.y + (to.y - from.y) * i / 8, button: 'left', buttons: 1});
    }
    await t.send('Input.dispatchMouseEvent', {type: 'mouseReleased', x: to.x, y: to.y, button: 'left', buttons: 0, clickCount: 1});
    await t.frames();
  };
  const centre = (t, expression) => t.js(`(() => { const r = (${expression}).getBoundingClientRect(); return {x: r.x + r.width / 2, y: r.y + r.height / 2}; })()`);
  const toastText = t => t.js(`${q('[data-toast]')}?.textContent.trim() ?? ''`);

  // ---------------------------------------------------------------- board: the toast, a column's drag, U
  // §10.2 Board "Undo" and §11 WP-134: the toast is fixed, out of the flow, so no card, column head or heading moves by a
  // pixel when it appears or goes. It goes by its ✕; it appears on a load of the receipt's address (the same board).
  for (const width of [1280, 1920]) {
    await check(`board.toast-moves-no-card.${width}px`, async () => {
      const t = await m10Tab('toast', {width});
      await boardTab(t);
      const bad = collect();
      const parts = '[data-board] [data-card], [data-board] summary, [data-board] [data-column-handle], main h1';
      const home = await columnOf(t, T4);
      const away = home === 'done' ? 'blocked' : 'done';
      bad.eq(await t.js(`getComputedStyle(${q('[data-move-message] [data-toast]')}).position`), 'fixed', 'the toast box is fixed');
      await moveTo(t, T4, away);
      await t.until(`${undoButton} != null`, 'the toast offers Undo');
      const receipt = await t.page();
      bad.ok(/[?&]moved=/.test(receipt), `the address holds the receipt while the toast is shown: ${receipt}`);
      await t.frames();
      const shown = await placesOf(t, parts);
      await t.click(`${qa('[data-move-message] [data-toast] button')}.find(b => !/undo/i.test(b.textContent))`);
      await t.until(`${q('[data-move-message] [data-toast]')}.textContent.trim() === ''`, 'the toast is closed by its ✕');
      await t.frames();
      bad.eq(await placesOf(t, parts), shown, 'no card, column head or heading moves when the toast goes');
      bad.ok(!/[?&]moved=/.test(await t.page()), 'closing the toast takes the receipt out of the address');
      await t.go('/board');
      const plain = await placesOf(t, parts);
      await t.go(receipt);
      await t.until(`${undoButton} != null`, 'the receipt\'s address draws the toast with Undo');
      await t.frames();
      bad.eq(await placesOf(t, parts), plain, 'no card, column head or heading moves when the toast appears');
      // Undo puts the card back for the cells that follow.
      await t.click(undoButton);
      await eventually(async () => (await columnOf(t, T4)) === home, 'Undo put the card back');
      bad.done();
    });
  }

  // §10.2 Board "Drag": a drop of a column's handle between two headers posts `action=move` with `column`, `anchor`
  // and the `hash` of `noted.toml` (and the form's token), nothing else; with the handle focused → posts `right`.
  await check('board.dragged-column-posts-move.1280px', async () => {
    const t = await m10Tab('column drag');
    await boardTab(t);
    const bad = collect();
    const handle = label => q(`[data-column-handle="${label}"]`);
    const labels = () => t.js(`${qa('[data-board] [data-column-handle]')}.map(h => h.dataset.columnHandle)`);
    await t.until(`${handle('done')}?.draggable && ${seen(handle('done'))}`, 'the handles are shown and draggable (fine pointer, from 900 px)');
    const before = await labels();
    assert.deepEqual(before, ['todo', 'doing', 'blocked', 'done'], 'the fixture\'s columns');
    const hash = await t.js(`${q('[data-add-column] form')}.elements.hash.value`);
    // "done" goes before "blocked": the two columns side by side in the window.
    await t.reveal(handle('blocked'));
    await t.reveal(handle('done'));
    const from = await centre(t, handle('done'));
    const to = await t.js(`(() => { const r = ${handle('blocked')}.closest('[data-board] > *').getBoundingClientRect(); return {x: r.x + r.width / 4, y: r.y + 60}; })()`);
    assert.ok(to.x > 0 && from.x < t.width, `both columns are in view (${j(from)} to ${j(to)})`);
    const n = posts(t, '/board/columns').length;
    await t.drag(from, to);
    await eventually(async () => posts(t, '/board/columns').length > n, 'the drop posts to /board/columns');
    const sent = await fieldsOf(t, posts(t, '/board/columns').at(-1));
    bad.eq([...sent.keys()].sort(), ['action', 'anchor', 'column', 'csrf', 'hash'], 'the fields of the drop');
    bad.eq({action: sent.get('action'), column: sent.get('column'), anchor: sent.get('anchor'), hash: sent.get('hash')},
      {action: 'move', column: 'done', anchor: 'blocked', hash}, 'the drop posts move with the column, the next column and the hash shown');
    await eventually(async () => j(await labels()) === j(['todo', 'doing', 'done', 'blocked']), 'the board shows the new order');
    bad.eq(await labels(), ['todo', 'doing', 'done', 'blocked'], 'the order after the drop');
    // The keyboard way back: the handle focused, →.
    await t.click(handle('done'));
    await t.until(`document.activeElement === ${handle('done')}`, 'the handle has the focus');
    const m = posts(t, '/board/columns').length;
    await t.key('ArrowRight');
    await eventually(async () => posts(t, '/board/columns').length > m, '→ posts');
    const right = await fieldsOf(t, posts(t, '/board/columns').at(-1));
    bad.eq({action: right.get('action'), column: right.get('column')}, {action: 'right', column: 'done'}, '→ on the handle posts right');
    await eventually(async () => j(await labels()) === j(before), 'the columns are back in their order');
    await boardTab(t);
    bad.eq(await labels(), before, 'the order after a reload');
    bad.done();
  });

  // §10.2 Board "Undo": U (a plain u outside a field) presses Undo; not with Shift, not in a field.
  await check('board.undo.by-the-u-key.1280px', async () => {
    const t = await m10Tab('u key');
    await boardTab(t);
    const bad = collect();
    const home = await columnOf(t, T4);
    const away = home === 'done' ? 'blocked' : 'done';
    await moveTo(t, T4, away);
    await t.until(`${undoButton} != null`, 'the toast offers Undo');
    await eventually(async () => (await columnOf(t, T4)) === away, 'the card moved');
    const n = cardPosts(t).length;
    const field = q('[data-live="board-controls"] input[name=q]');
    await t.click(field);
    await t.type('u');
    await t.frames();
    bad.eq(await t.js(`${field}.value`), 'u', 'u in a field is typed');
    await t.key('Backspace');
    await t.click(q('main h1'));
    await t.type('U');
    await t.frames();
    bad.eq(cardPosts(t).length, n, 'neither u in a field nor Shift+U posts');
    bad.eq(await columnOf(t, T4), away, 'the card stays after u in a field and Shift+U');
    await t.type('u');
    await eventually(() => cardPosts(t).length > n, 'u posts the Undo form');
    const sent = await fieldsOf(t, cardPosts(t).at(-1));
    bad.eq({slot: sent.get('slot'), column: sent.get('column')}, {slot: 'rank', column: home}, 'u posts the Undo form: back to its column at its rank');
    await eventually(async () => (await columnOf(t, T4)) === home, 'u put the card back');
    await boardTab(t);
    bad.eq(await columnOf(t, T4), home, 'the card after u and a reload');
    bad.done();
  });

  // ---------------------------------------------------------------- the picker
  // §10.3 "Picker": typing filters by a case-folded substring and never hides a ticked option; "N of M" follows.
  await check('picker.filters-and-keeps-a-ticked-option.1280px.mouse', async () => {
    const t = await m10Tab('picker');
    await t.go(itemUrl(T1));
    const bad = collect();
    const pop = `${qa('[data-side] details[data-pop]')}.find(d => d.querySelector('[data-pick=label]'))`;
    const option = value => `${pop}.querySelector('[data-pick-list] input[value="${value}"]').closest('label')`;
    const shownOptions = () => t.js(`[...${pop}.querySelectorAll('[data-pick-list] input')].filter(b => b.closest('label').checkVisibility()).map(b => b.value)`);
    const count = () => t.js(`${pop}.querySelector('[data-pick-count]').textContent.trim()`);
    await t.click(`${pop}.querySelector(':scope > summary')`);
    await t.until(`${pop}.open`, 'the Labels pop-over opened');
    await t.until(seen(`${pop}.querySelector('[data-pick-search]')`), 'the search field is shown with a script');
    const all = await shownOptions();
    bad.eq(all, ['blocked', 'doing', 'done', 'hardware', 'hpc', 'reading', 'todo'], 'every option is shown before a search');
    await t.click(option('reading'));
    await t.until(`${option('reading')}.querySelector('input').checked`, 'reading is ticked');
    await t.click(`${pop}.querySelector('[data-pick-search]')`);
    await t.type('DO');
    await t.frames();
    bad.eq(await shownOptions(), ['doing', 'done', 'hpc', 'reading', 'todo'], '"DO" shows the matches (any case) and every ticked option');
    bad.eq(await count(), '5 of 7', 'the count follows the search');
    await t.key('Backspace', {repeat: 2});
    await t.frames();
    bad.eq(await shownOptions(), all, 'an empty search shows every option again');
    bad.eq(await count(), '7 of 7', 'the count with an empty search');
    // Save posts the ticks with the set that the page showed.
    await t.submitted(() => t.click(`${pop}.querySelector('button:not([name])')`), 'Save of the labels', 200);
    const sent = await fieldsOf(t, posts(t, `/items/${T1}/labels`).at(-1));
    bad.eq(sent.getAll('label').sort(), ['doing', 'hpc', 'reading'], 'the posted labels');
    bad.eq(sent.getAll('was').sort(), ['doing', 'hpc'], 'the posted set the page showed');
    bad.ok(await t.js(`${q('[data-side]')}.textContent.includes('reading')`), 'the side column shows the new label');
    // Put the labels back for the cells that follow (and for a repeat).
    await t.click(`${pop}.querySelector(':scope > summary')`);
    await t.until(`${pop}.open`, 'the Labels pop-over opened again');
    await t.click(option('reading'));
    await t.until(`!${option('reading')}.querySelector('input').checked`, 'reading is unticked');
    await t.submitted(() => t.click(`${pop}.querySelector('button:not([name])')`), 'Save of the labels as they were', 200);
    bad.eq((await fieldsOf(t, posts(t, `/items/${T1}/labels`).at(-1))).getAll('label').sort(), ['doing', 'hpc'], 'the labels are back');
    bad.done();
  });

  // ---------------------------------------------------------------- the workflow graph
  // §10.2 Workflows "With a script": the graph's gestures edit the draft and redraw it through the preview; none writes.
  for (const width of [1280, 1920]) {
    await check(`workflow.graph-gestures.${width}px.mouse`, async () => {
      const t = await m10Tab('graph', {width});
      await t.go('/workflows/onboarding');
      const bad = collect();
      const node = k => q(`[data-dag-node="${k}"]`);
      const port = k => q(`[data-dag-port="${k}"]`);
      const edge = v => q(`[data-dag-edge="${v}"]`);
      const need = v => `${qa('input[name=need]')}.find(b => b.value === ${j(v)})`;
      const previews = () => posts(t, '/workflows/onboarding/preview').length;
      const writes = () => posts(t, /^\/workflows\/onboarding(\/stages)?$/).length;
      const drawn = async n => { await eventually(() => previews() >= n, 'the graph is drawn again'); await t.until(`${q('[data-dag]')}?.parentElement.getAttribute('aria-busy') !== 'true' && ${node('okta')}?.getAttribute('tabindex') === '0'`, 'the new picture is decorated'); await t.frames(); };
      await t.until(`${node('okta')}?.getAttribute('tabindex') === '0'`, 'the script made the nodes focusable');
      bad.eq(await t.js(`${need('mail:okta')}.checked`), true, 'the fixture: mail needs okta');
      // A click on a line, then Delete: the need goes.
      await t.reveal(q('[data-dag]'));
      const mid = await t.js(`(() => { const p = ${edge('mail:okta')}; const at = p.getPointAtLength(p.getTotalLength() / 2); const m = p.getScreenCTM(); return {x: m.a * at.x + m.c * at.y + m.e, y: m.b * at.x + m.d * at.y + m.f}; })()`);
      await t.pointerAt(mid.x, mid.y);
      await t.until(`${edge('mail:okta')}?.getAttribute('aria-current') === 'true'`, 'a click chooses the line');
      let n = previews();
      await t.key('Delete');
      await drawn(n + 1);
      bad.eq(await t.js(`${need('mail:okta')}.checked`), false, 'Delete removes the need from the draft');
      bad.ok(await t.js(`!${edge('mail:okta')}`), 'the line is gone from the picture');
      // A port pressed and released on another node: that node needs the first.
      n = previews();
      await pointerDrag(t, await centre(t, port('okta')), await centre(t, node('mail')));
      await drawn(n + 1);
      bad.eq(await t.js(`${need('mail:okta')}.checked`), true, 'okta\'s port released on mail: mail needs okta');
      bad.ok(await t.js(`!!${edge('mail:okta')}`), 'the line is drawn again');
      // A drop that would close a cycle is refused before it is drawn.
      n = previews();
      await pointerDrag(t, await centre(t, port('mail')), await centre(t, node('okta')));
      bad.eq(await t.js(`${need('okta:mail')}.checked`), false, 'mail\'s port released on okta (a cycle) changes nothing');
      bad.eq(previews(), n, 'a refused drop is not drawn');
      bad.ok(/cannot need/.test(await toastText(t)), `the toast says why: ${j(await toastText(t))}`);
      // A release on empty space adds a stage that needs the one dragged from, its name focused.
      const empty = await t.js(`(() => { const d = ${q('[data-dag]')}, r = d.getBoundingClientRect();
        for (let y = r.bottom - 6; y > r.y; y -= 6) for (let x = r.x + 6; x < r.right; x += 12) { const e = document.elementFromPoint(x, y);
          if (e && d.parentElement.contains(e) && !e.closest('[data-dag-node], [data-dag-edge]') && e.localName !== 'path') return {x, y}; } return null; })()`);
      bad.ok(empty, 'the picture has an empty point');
      if (empty) {
        n = previews();
        await pointerDrag(t, await centre(t, port('slurm')), empty);
        await drawn(n + 1);
        const added = await t.js(`${qa('input[name=stage_key]')}.map(i => i.value).filter(v => v.startsWith('new-'))`);
        bad.eq(added, ['new-1'], 'a release on empty space adds one stage');
        bad.eq(await t.js(`${need('new-1:slurm')}?.checked`), true, 'the new stage needs the stage dragged from');
        bad.eq(await t.js(`document.activeElement?.name`), 'stage_name', 'the new stage\'s name has the focus');
        bad.ok(await t.js(`!!${node('new-1')}`), 'the new stage is in the picture');
      }
      // A node is focusable, and Enter selects its card.
      await t.tabTo(node('slurm'));
      await t.key('Enter');
      await t.until(`document.activeElement?.name === 'stage_name'`, 'Enter on a node focuses a stage name');
      bad.eq(await t.js(`document.activeElement.closest('li').querySelector('input[name=stage_key]').value`), 'slurm', 'Enter on slurm\'s node selects slurm\'s card');
      bad.eq(writes(), 0, 'no gesture writes: only previews were posted');
      bad.ok(await t.js(`${q('form[data-draft]')}.hasAttribute('data-unsaved')`), 'the form is marked unsaved');
      bad.done();
    });
  }

  // ---------------------------------------------------------------- Items
  // §10.2 Items: with a script the filter applies 250 ms after the last change; the list is replaced and the focus stays.
  await check('items.live-filter.1280px.mouse', async () => {
    const t = await m10Tab('items filter');
    await t.go('/items?sort=title');
    const bad = collect();
    const rows = () => t.js(`${qa('[data-items] [data-item]')}.map(r => r.dataset.item)`);
    const before = await rows();
    const field = q('[data-filter] input[name=q]');
    const loads = () => t.requests.filter(r => r.type === 'Document' && r.path.startsWith('/items?')).length;
    await t.click(field);
    const n = loads();
    await t.type('slurm');
    await t.until(`new URLSearchParams(location.search).get('q') === 'slurm' && document.readyState === 'complete'`, 'the filter applies itself');
    await t.until(`document.activeElement === ${field}`, 'the focus is back in the search field');
    await t.frames();
    bad.eq(loads() - n, 1, 'five quick key presses make one request');
    bad.eq(await t.js(`[${field}.value, ${field}.selectionStart]`), ['slurm', 5], 'the field keeps the text and the caret');
    bad.eq(await t.js(`new URLSearchParams(location.search).get('sort')`), 'title', 'the other filters are kept');
    const after = await rows();
    bad.ok(after.length > 0 && after.length < before.length, `the list is narrowed: ${after.length} of ${before.length}`);
    bad.ok(after.every(id => before.includes(id)), 'every row is one of the list before');
    bad.done();
  });

  // §10.2 Items "Preview pane": from 1280 px a click on a row's empty part shows the peek and `open=ID`; the title stays a
  // link; `/items?open=ID` opens it on a load; the pane holds no action. Under 1280 px a click does nothing.
  for (const width of [1280, 1920, 1100]) {
    await check(`items.preview-pane.${width}px.mouse`, async () => {
      const t = await m10Tab('items peek', {width});
      await t.go('/items?kind=todo&sort=title');
      const bad = collect();
      const row = q(`[data-items] [data-item="${T3}"]`);
      const pane = q('[data-peek]');
      const peeks = () => t.requests.filter(r => r.path === `/items/${T3}/peek`).length;
      bad.ok(await t.js(`!!${row}?.querySelector('a[href="/items/${T3}"]')`), 'the row\'s title is a link');
      await t.click(row, {left: true});
      if (width < 1280) {
        await t.frames();
        bad.eq(peeks(), 0, 'under 1280 px a click on a row asks for no preview');
        bad.ok(await t.js(`!${seen(pane)}`), 'under 1280 px the pane is not shown');
        bad.eq(await t.page(), '/items?kind=todo&sort=title', 'the page stays');
        bad.done();
        return;
      }
      await t.until(`${seen(pane)} && ${pane}.textContent.trim() !== ''`, 'the pane shows the item');
      bad.eq(peeks(), 1, 'one request for the preview');
      bad.eq(await t.js(`new URLSearchParams(location.search).get('open')`), T3, 'the address names the open item');
      bad.eq(await t.js(`${row}.getAttribute('aria-current')`), 'true', 'the row is marked');
      bad.ok(await t.js(`!!${pane}.querySelector('a[href="/items/${T3}"]')`), 'the pane has "Open"');
      bad.ok(await t.js(`!${pane}.querySelector('form, button, input, select, textarea')`), 'the pane holds no action');
      bad.eq(await t.page(), `/items?kind=todo&sort=title&open=${T3}`, 'no navigation');
      // The address opens it on a load.
      await t.go(`/items?kind=todo&sort=title&open=${T3}`);
      await t.until(`${seen(pane)} && ${pane}.textContent.trim() !== ''`, 'the address opens the pane on a load');
      // A second click on the row closes it.
      await t.click(row, {left: true});
      await t.until(`!${seen(pane)}`, 'a second click closes the pane');
      bad.eq(await t.js(`new URLSearchParams(location.search).has('open')`), false, 'closing takes open= out of the address');
      bad.done();
    });
  }

  // §10.2 Items: with the pane open "the title stays a link": every row still shows its title (at least 120 px of it, or
  // all of a shorter one), the main part of the item reference.
  for (const width of [1280, 1920]) {
    await check(`items.preview-pane-keeps-the-titles.${width}px.mouse`, async () => {
      const t = await m10Tab('items titles', {width});
      await t.go(`/items?kind=todo&sort=title&open=${T3}`);
      await t.until(`${seen(q('[data-peek]'))} && ${q('[data-peek]')}.textContent.trim() !== ''`, 'the pane shows the item');
      await t.frames();
      const bad = collect();
      // The natural width comes from the text and the link's font: a clipped inline-block reports a scrollWidth of 0.
      const titles = await t.js(`(() => { const pen = document.createElement('canvas').getContext('2d');
        return ${qa('[data-items] [data-item]')}.map(row => { const a = row.querySelector('a[href="/items/' + row.dataset.item + '"]');
        if (!a) return [row.dataset.item, 'no link', 0, 0];
        pen.font = getComputedStyle(a).font;
        const r = a.getBoundingClientRect(); let shown = r.width;
        for (let e = a.parentElement; e && e !== document.body; e = e.parentElement) { const c = e.getBoundingClientRect(), s = getComputedStyle(e);
          if (s.overflowX !== 'visible') shown = Math.min(shown, Math.max(0, Math.min(r.right, c.right) - Math.max(r.x, c.x))); }
        return [a.textContent.trim(), a.checkVisibility() ? 'visible' : 'hidden', Math.round(shown),
          Math.floor(Math.min(pen.measureText(a.textContent.trim()).width, 120))]; }); })()`);
      bad.ok(titles.length >= 5, `the list has rows: ${titles.length}`);
      const short = titles.filter(([, v, shown, want]) => v !== 'visible' || shown < want);
      bad.eq(short, [], 'every row shows its title beside the pane');
      bad.done();
    });
  }

  // ---------------------------------------------------------------- the editor page
  const detailsColumn = q('[role=group][aria-label=Details]');
  const textPane = `${textareaOf(0)}.closest('label')`;
  const previewPane = `${q('[data-editor-preview]')}.parentElement`;
  const box = expression => t => t.rect(expression);
  // §10.2 "Editor pages": text | preview | details from 1280 px, the panes down to the bottom edge, the window still.
  for (const width of [1280, 1920]) {
    await check(`editor.text-preview-and-details-the-same-height.${width}px.mouse`, async () => {
      const t = await m10Tab('panes', {width});
      await previewPage(t, {path: `/items/${T1}/edit`});
      await t.until(seen(`${q('[data-editor-preview]')}`), 'the preview is shown');
      const bad = collect();
      const [text, preview, details] = [await box(textPane)(t), await box(previewPane)(t), await box(detailsColumn)(t)];
      bad.ok(text && preview && details, 'the three panes are there');
      if (text && preview && details) {
        const near = (a, b) => Math.abs(a - b) <= 1;
        bad.ok(near(text.y, preview.y) && near(text.y, details.y), `the panes start at one height: ${[text.y, preview.y, details.y]}`);
        bad.ok(near(text.bottom, preview.bottom) && near(text.bottom, details.bottom), `the panes end at one height: ${[text.bottom, preview.bottom, details.bottom]}`);
        bad.ok(text.right <= preview.x && preview.right <= details.x, `text, preview and details from the left: ${[text.x, preview.x, details.x]}`);
        bad.ok(near(details.w, width >= 1920 ? 360 : 340), `the details column is --side wide: ${details.w}`);
        bad.ok(details.bottom <= t.height && details.bottom > t.height - 80, `the panes reach down to the window's bottom edge: ${details.bottom} of ${t.height}`);
      }
      bad.ok(await t.js('document.scrollingElement.scrollHeight <= innerHeight'), 'the window does not scroll');
      bad.done();
    });
  }

  // From 900 to 1279 px the details column is a "Details" button in the bar and a drawer over the preview.
  await check('editor.details-drawer.1100px.mouse', async () => {
    const t = await m10Tab('drawer', {width: 1100});
    await previewPage(t, {path: `/items/${T1}/edit`});
    const bad = collect();
    const button = `${qa('button[aria-controls]')}.find(b => b.getAttribute('aria-controls') === ${detailsColumn}?.id)`;
    await t.until(seen(button), 'the bar shows "Details"');
    bad.eq(await t.js(`${button}.textContent.trim()`), 'Details', 'the button\'s name');
    bad.ok(await t.js(`!${seen(detailsColumn)}`), 'the drawer starts closed');
    await t.click(button);
    await t.until(seen(detailsColumn), 'Details opens the drawer');
    bad.eq(await t.js(`${button}.getAttribute('aria-expanded')`), 'true', 'the button says it is open');
    const [preview, details] = [await box(previewPane)(t), await box(detailsColumn)(t)];
    bad.ok(Math.abs(details.w - 300) <= 1, `the drawer is --side wide: ${details.w}`);
    bad.ok(details.x < preview.right && details.right > preview.x && details.right <= t.width, `the drawer lies over the preview: ${j(details)} over ${j(preview)}`);
    const under = await t.js(`(() => { const r = ${detailsColumn}.getBoundingClientRect(); const e = document.elementFromPoint(r.x + r.width / 2, r.y + 20); return ${detailsColumn}.contains(e); })()`);
    bad.ok(under, 'the drawer is on top where it lies over the preview');
    bad.ok(await t.js(`!!${detailsColumn}.querySelector('input[name=title]')`), 'the drawer holds the title field');
    await t.click(button);
    await t.until(`!${seen(detailsColumn)}`, 'Details closes the drawer');
    // Without the preview the details column stands beside the text and the button goes.
    await t.click(switchBtn('Preview'));
    await t.until(`!${seen(button)} && ${seen(detailsColumn)}`, 'without the preview the column is in place');
    const [text, column] = [await box(textPane)(t), await box(detailsColumn)(t)];
    bad.ok(text.right <= column.x, `the column is beside the text: ${text.right} ≤ ${column.x}`);
    await t.click(switchBtn('Preview'));
    bad.done();
  });

  // Below 900 px the page is one column with the pane tabs Write and Read.
  await check('editor.write-and-read-tabs.390px.touch', async () => {
    const t = await m10Tab('tabs', {width: 390, touch: true});
    await previewPage(t, {rich: 'off', path: `/items/${N2}/edit`});
    const bad = collect();
    const write = paneBtn('Write'), read = paneBtn('Read');
    await t.until(`${seen(write)} && ${seen(read)}`, 'the tabs Write and Read');
    bad.eq(await t.js(`[${write}.getAttribute('aria-pressed'), ${read}.getAttribute('aria-pressed')]`), ['true', 'false'], 'Write is the tab at first');
    bad.ok(await t.js(`${seen(textareaOf(0))} && !${seen(q('[data-editor-preview]'))}`), 'Write shows the text and not the preview');
    await t.click(textareaOf(0));
    await t.key('End', {mods: COMMAND === 4 ? 4 : 2});
    await t.insert('\n\nTabword');
    const n = t.requests.filter(r => r.method === 'POST' && r.path.startsWith('/preview')).length;
    await t.click(read);
    await t.until(`${seen(q('[data-editor-preview]'))} && ${q('[data-editor-preview]')}.textContent.includes('Tabword')`, 'Read shows the preview of the typed text');
    bad.ok(t.requests.filter(r => r.method === 'POST' && r.path.startsWith('/preview')).length > n, 'Read asks for the preview of the text');
    bad.eq(await t.js(`[${write}.getAttribute('aria-pressed'), ${read}.getAttribute('aria-pressed')]`), ['false', 'true'], 'Read is the tab');
    bad.ok(await t.js(`!${seen(textareaOf(0))}`), 'Read hides the text');
    const panes = await t.js(`[${textPane}, ${previewPane}].map(e => e.getBoundingClientRect().width)`);
    bad.ok(panes[1] >= 300, `the preview has the column: ${panes}`);
    await t.click(write);
    await t.until(seen(textareaOf(0)), 'Write shows the text again');
    bad.ok(await t.js(`${textareaOf(0)}.value.includes('Tabword')`), 'the typed text is kept');
    bad.ok(await t.js(`!${seen(q('[data-editor-preview]'))}`), 'Write hides the preview');
    bad.done();
  });

  // ---------------------------------------------------------------- resources
  // §10.2 "Resources (v1.3)": Add link, Edit and Delete are pop-overs, each its own form with its own hash; with and without
  // a script.
  const resourceCard = name => `${qa('[data-resource-list] > li')}.find(li => li.textContent.includes(${j(name)}))`;
  const popOf = (scope, name) => `[...(${scope}).querySelectorAll('details[data-pop]')].find(d => d.querySelector(':scope > summary').textContent.trim() === ${j(name)})`;
  const openPop = async (t, scope, name) => {
    await t.click(`${popOf(scope, name)}.querySelector(':scope > summary')`);
    await t.until(`${popOf(scope, name)}.open`, `${name} opened`);
  };
  const retype = async (t, expression, text) => { await t.click(expression); await t.selectAll(); await t.key('Backspace'); await t.insert(text); };
  for (const [width, touch, script] of [[1280, false, true], [390, true, false]]) {
    await check(`resource.add-edit-and-delete-a-link.${width}px.${variant(touch)}.${script ? 'script' : 'no-script'}`, async () => {
      const t = await m10Tab('link', {width, touch, script});
      await t.go(itemUrl(T1));
      const bad = collect();
      const panel = q('#resources');
      const title = `Added at ${width}`, edited = `Edited at ${width}`;
      await openPop(t, panel, 'Add link');
      const add = `${popOf(panel, 'Add link')}.querySelector('form')`;
      await retype(t, `${add}.elements.url`, `https://example.invalid/added-${width}`);
      await retype(t, `${add}.elements.title`, title);
      bad.eq(await t.js(`${add}.elements.archive.checked`), false, 'Archive now starts off (no request leaves the machine)');
      await t.submitted(() => t.click(`${add}.querySelector('button:not([name])')`), 'Add link', 200);
      bad.ok(await t.js(`!!${resourceCard(title)}`), 'the new link has a card');
      // Edit: the title, with the hash of the page.
      await openPop(t, resourceCard(title), 'Edit');
      const edit = `${popOf(resourceCard(title), 'Edit')}.querySelector('form')`;
      bad.eq(await t.js(`${edit}.elements.url.value`), `https://example.invalid/added-${width}`, 'Edit holds the address');
      await retype(t, `${edit}.elements.title`, edited);
      await t.submitted(() => t.click(`${edit}.querySelector('button:not([name])')`), 'Save of the link', 200);
      bad.ok(await t.js(`!!${resourceCard(edited)} && !${resourceCard(title)}`), 'the card shows the new title');
      const sent = await fieldsOf(t, posts(t, /^\/items\/[^/]+\/resources\/[^/]+$/).at(-1));
      bad.ok(/^[0-9a-f]{64}$/.test(sent.get('hash') ?? ''), 'Edit posts the hash it showed');
      // Delete: one sentence and a button.
      await openPop(t, resourceCard(edited), 'Delete');
      const del = `${popOf(resourceCard(edited), 'Delete')}.querySelector('form')`;
      bad.ok(await t.js(`${del}.textContent.includes('Remove this link?')`), 'Delete asks "Remove this link?"');
      await t.submitted(() => t.click(`${del}.querySelector('button:not([name])')`), 'Delete of the link', 200);
      bad.ok(await t.js(`!${resourceCard(edited)}`), 'the card is gone');
      bad.ok(await t.js(`!!${resourceCard('Sample account guide')}`), 'the other link stays');
      bad.done();
    });
  }

  // Attach file: a few bytes from a temporary directory, chosen through the page's own file input.
  await check('resource.attach-a-file.1280px.mouse', async () => {
    const t = await m10Tab('attach');
    const dir = await mkdtemp(join(tmpdir(), 'wp142-'));
    try {
      const bytes = 'six by\n';
      const file = join(dir, 'notes-wp142.txt');
      await writeFile(file, bytes);
      const sha = createHash('sha256').update(bytes).digest('hex');
      await t.go(itemUrl(T1));
      const bad = collect();
      const panel = q('#resources');
      await openPop(t, panel, 'Attach file');
      const form = `${popOf(panel, 'Attach file')}.querySelector('form')`;
      bad.eq(await t.js(`[${form}.method, ${form}.enctype, ${form}.hasAttribute('data-upload')]`), ['post', 'multipart/form-data', true], 'a multipart post with the hook data-upload');
      bad.eq(await t.js(`[...${form}.elements].map(e => e.name).filter(n => ['csrf', 'hash', 'title', 'file'].includes(n))`), ['csrf', 'hash', 'title', 'file'], 'the fields in the order of D45');
      const {result} = await t.send('Runtime.evaluate', {expression: `${form}.elements.file`});
      await t.send('DOM.setFileInputFiles', {files: [file], objectId: result.objectId});
      await t.until(`${form}.elements.file.files.length === 1`, 'the file is chosen');
      await t.submitted(() => t.click(`${form}.querySelector('button:not([name])')`), 'Attach file', 200);
      const card = q(`[data-file="${sha}"]`);
      bad.ok(await t.js(`!!${card}`), `the file has a card whose data-file is its hash (cards: ${await t.js(`${qa('[data-file]')}.map(c => c.dataset.file).join()`)})`);
      bad.ok(await t.js(`${card}?.textContent.includes('notes-wp142.txt')`), 'the card names the file');
      const open = await t.js(`[...(${card}?.querySelectorAll('a[href]') ?? [])].map(a => [a.textContent.trim(), a.getAttribute('href'), a.hasAttribute('download')])`);
      bad.ok(open.some(([n, h, d]) => n === 'Open' && h === `/blobs/${sha}` && !d), `"Open" is the blob: ${j(open)}`);
      bad.ok(open.some(([n, h, d]) => n === 'Download' && h.startsWith(`/blobs/${sha}`) && d), `"Download" is the blob with download: ${j(open)}`);
      // Delete: the resource goes, the file stays in the store.
      await openPop(t, card, 'Delete');
      const del = `${popOf(card, 'Delete')}.querySelector('form')`;
      bad.ok(await t.js(`${del}.textContent.includes('Remove this file? The file stays in the store.')`), 'Delete says the file stays');
      await t.submitted(() => t.click(`${del}.querySelector('button:not([name])')`), 'Delete of the file', 200);
      bad.ok(await t.js(`!${card}`), 'the file\'s card is gone');
      bad.done();
    } finally { await rm(dir, {recursive: true, force: true}); }
  });

  // A stale save keeps the typed title: Edit is its own form with the hash it showed; a 409 draws the page with that pop-over
  // open, the typed title and `data-unsaved`, and nothing is written.
  await check('resource.stale-edit-keeps-the-typed-title.1280px.mouse', async () => {
    const a = await m10Tab('stale edit A'), b = await m10Tab('stale edit B');
    await a.go(itemUrl(T1)); await b.go(itemUrl(T1));
    const bad = collect();
    const guide = '#resource-ref001';
    const edit = `${popOf(q(guide), 'Edit')}.querySelector('form')`;
    await openPop(a, q(guide), 'Edit');
    await retype(a, `${edit}.elements.title`, 'Typed in A');
    await openPop(b, q(guide), 'Edit');
    await retype(b, `${edit}.elements.title`, 'Saved in B');
    await b.submitted(() => b.click(`${edit}.querySelector('button:not([name])')`), 'B saves', 200);
    await a.submitted(() => a.click(`${edit}.querySelector('button:not([name])')`), 'A saves with the old hash', 409);
    bad.ok(await a.js(`${popOf(q(guide), 'Edit')}?.open`), 'the 409 draws the page with the Edit pop-over open');
    bad.eq(await a.js(`${edit}.elements.title.value`), 'Typed in A', 'the typed title is kept');
    bad.ok(await a.js(`!!${edit}.closest('[data-unsaved]') || ${edit}.hasAttribute('data-unsaved')`), 'the form is marked data-unsaved');
    const stored = await readFileOf('m10', `items/${T1}.md`);
    bad.ok(stored.includes('Saved in B') && !stored.includes('Typed in A'), 'the store has B\'s title and not A\'s');
    // Put the title back for the cells that follow.
    await b.go(itemUrl(T1));
    await openPop(b, q(guide), 'Edit');
    await retype(b, `${edit}.elements.title`, 'Sample account guide');
    await b.submitted(() => b.click(`${edit}.querySelector('button:not([name])')`), 'B puts the title back', 200);
    bad.done();
  });

  // ---------------------------------------------------------------- the card's fragment after a native move
  // §10.2 Board "Undo" and D40: the receipt's address `/board?moved=…#card-ID` draws the toast "scrolled to the card and
  // not to the top", with and without a script. With a script, core.js's first `hello` of the live events refreshes the
  // page and replaces the board region, so the card that was `:target` is a new element; the window must still show it.
  for (const height of [844, 420]) {
    await check(`board.receipt-address-scrolls-to-the-card.1280x${height}`, async () => {
      const n = await m10Tab('native move', {script: false, height});
      await boardTab(n);
      const bad = collect();
      const home = await columnOf(n, T4);
      const away = home === 'done' ? 'blocked' : 'done';
      // Some point of the card is what the window shows there (a sticky column head may cover its top).
      const view = t => t.js(`(() => { const c = ${card(T4)}; if (!c) return {shown: false, why: 'no card'}; const r = c.getBoundingClientRect();
        let shown = false;
        for (const fy of [0.25, 0.5, 0.75]) for (const fx of [0.25, 0.5, 0.75]) {
          const x = r.x + r.width * fx, y = r.y + r.height * fy;
          if (x >= 0 && x < innerWidth && y >= 0 && y < innerHeight && c.contains(document.elementFromPoint(x, y))) shown = true;
        }
        const scrolled = []; for (let e = c.parentElement; e; e = e.parentElement) if (e.scrollLeft || e.scrollTop) scrolled.push((e.dataset.live ?? e.localName) + ' ' + e.scrollLeft + ',' + e.scrollTop);
        return {shown, why: 'card at ' + [r.x, r.y, r.width, r.height].map(Math.round).join(',') + ' in ' + innerWidth + 'x' + innerHeight + '; scrolled: ' + (scrolled.join('; ') || 'nothing')}; })()`);
      const before = await view(n);
      await n.submitted(() => moveTo(n, T4, away), 'the native move', 200);
      const address = await n.js('location.pathname + location.search + location.hash');
      bad.ok(address.endsWith(`#card-${T4}`), `the redirect names the card: ${address}`);
      bad.eq(await n.js(`document.querySelector(':target')?.dataset.card ?? null`), T4, 'without a script the card is the target');
      const native = await view(n);
      bad.ok(native.shown, `without a script the window shows the card: ${native.why}`);
      const s = await m10Tab('scripted receipt', {height});
      await s.go(address);
      await s.until(`${undoButton} != null`, 'the toast with Undo');
      const loaded = await view(s);
      // The live events' first hello refreshes the page; the card must still be in view after that refresh.
      const refreshed = await eventually(() => s.requests.some(r => r.type === 'Fetch' && r.method === 'GET' && r.path.startsWith('/board?moved=') && r.status), 'the first live refresh', 5000).then(() => true, () => false);
      await s.frames();
      const after = await view(s);
      bad.ok(after.shown, `with the scripts on the window still shows the card ${refreshed ? 'after the first live refresh' : '(no refresh seen)'}: ${after.why}`);
      bad.eq(await s.js('location.hash'), `#card-${T4}`, 'the fragment stays in the address');
      const target = await s.js(`document.querySelector(':target')?.dataset.card ?? null`);
      console.log(`NOTE board receipt at 1280x${height} with scripts: at the load ${loaded.why}; :target is ${target ?? 'none'} after ${refreshed ? 'the hello refresh of core.js (refresh, region.replaceWith)' : 'the load (no refresh seen)'}; before the move: ${before.why}`);
      await s.click(undoButton);
      await eventually(async () => (await columnOf(s, T4)) === home, 'Undo put the card back');
      bad.done();
    });
  }

  // ================================================================ M11: the parent tree and the stage page (WP-161)
  // These cells run on a store of their own (`m11`: a copy of `store-v12` with the items of `m11_store` in browser.rs, and
  // no repository). Every expectation is a sentence of DESIGN.md §10.2 "Parent tree" (D46) or "The stage page" (D47); a
  // cell whose page does not meet it stays as it is and is listed in KNOWN_RED with its finding. Each run of a cell that
  // writes takes items of its own (`m11Take`), so that BROWSER_REPEAT works.
  {
    const m11Tab = (label, o = {}) => openTab({origin: origins.m11, width: 1280, label, ...o});
    const m11Items = await poolOf('m11');
    const m11Used = {};
    const m11Take = prefix => {
      const n = m11Used[prefix] = (m11Used[prefix] ?? 0) + 1;
      const title = `${prefix} ${String(n).padStart(2, '0')}`;
      const id = m11Items.get(title);
      assert.ok(id, `browser.rs made no "${title}" on m11: raise its count in m11_store`);
      return {id, title};
    };
    const [TA, TB, TC, TD] = ['Tree root A', 'Tree branch B', 'Tree twig C', 'Tree leaf D'].map(title => m11Items.get(title));
    const pathOfD = 'Tree root A › Tree branch B › Tree twig C › Tree leaf D';
    const m11File = id => readFileOf('m11', `items/${id}.md`);
    const storedParent = async id => /^parent = "(.*)"$/m.exec(await m11File(id))?.[1] ?? '';
    // Every path under the store's `items/` with the hash of its bytes, sorted: a write anywhere there changes it.
    const m11ItemsTree = async () => {
      const {readdir} = await import('node:fs/promises');
      const root = `${servers.m11.store}/items`;
      const files = (await readdir(root, {recursive: true, withFileTypes: true})).filter(e => e.isFile())
        .map(e => join(e.parentPath ?? e.path, e.name)).sort();
      return Promise.all(files.map(async f => [f.slice(root.length + 1), createHash('sha256').update(await readFile(f)).digest('hex')]));
    };
    const shown = (t, expression) => t.js(seen(expression));
    const flat = expression => `(${expression})?.textContent.replace(/\\s+/g, ' ').trim()`;

    // ---------------------------------------------------------------- parent.tree: the parts of a pop-over with the tree
    // `pop` is an expression for the `details[data-pop]` that holds the tree; every part is found by its hook, role or name.
    const treeParts = pop => {
      const root = `${pop}.querySelector('[data-tree]')`;
      return {
        pop, root,
        summary: `${pop}.querySelector(':scope > summary')`,
        row: id => `${root}.querySelector('li[data-tree-item="${id}"]')`,
        radio: id => `${root}.querySelector('li[data-tree-item="${id}"] input[type=radio][name=parent][value="${id}"]')`,
        fold: id => `${root}.querySelector('li[data-tree-item="${id}"] > details')`,
        find: `${pop}.querySelector('[data-tree-search]')`,
        count: `${pop}.querySelector('[data-tree-count]')`,
        chosen: `${pop}.querySelector('[data-tree-chosen=""]')`,
        move: `${pop}.querySelector('button[name=action][value=to]')`,
        cancel: `${pop}.querySelector('a[data-cancel]')`,
      };
    };
    const itemTree = treeParts(parentPop);
    const editorTree = treeParts(`${qa('details[data-pop]')}.find(d => d.querySelector('[data-tree]'))`);
    // What Cancel puts back: the ticked radios, the Find text and every fold of the tree in document order.
    const treeState = (t, p) => t.js(`({ticked: [...${p.root}.querySelectorAll('input[type=radio]:checked')].map(b => b.value),
      find: ${p.find}.value, folds: [...${p.root}.querySelectorAll('details')].map(d => d.open)})`);
    const openPop = async (t, p) => { await t.click(p.summary); await t.until(`${p.pop}.open`, 'the pop-over opened'); await t.frames(); };
    const openFold = async (t, p, id) => {
      await t.click(`${p.fold(id)}.querySelector(':scope > summary')`, {left: true});
      await t.until(`${p.fold(id)}.open`, `the branch of ${id} opened`);
    };
    const tickRow = async (t, p, id) => { await t.click(`${p.radio(id)}.closest('label')`); await t.until(`${p.radio(id)}.checked`, `the row of ${id} is ticked`); };
    const typeFind = async (t, p, text) => {
      await t.click(p.find);
      await t.type(text);
      await t.until(`${p.find}.value === ${j(text)}`, `Find holds ${j(text)}`);
      await t.frames();
    };
    // The closed state of every fold around a row, inside the tree, the nearest first.
    const foldsAround = (t, p, id) => t.js(`[...(function* (el) { for (let d = el.parentElement.closest('details'); d && ${p.root}.contains(d); d = d.parentElement.closest('details')) yield d.open; })(${p.row(id)})]`);

    // "the Find field … filters case-insensitively by the title, a row stays when it or a row below it matches and the
    // branches with a match open; `data-tree-count` reads "n of N"; `data-tree-chosen` is rewritten with the path of the
    // ticked radio"; a branch is "closed unless it is on the path to the chosen row or holds a match".
    await check('parent.tree.open-a-branch-find-choose-move', async () => {
      const {id} = m11Take('Tree mover');
      const t = await m11Tab('tree');
      const p = itemTree;
      await t.go(itemUrl(id));
      await openPop(t, p);
      const bad = collect();
      bad.eq(await t.js(`${p.fold(TA)}.open`), false, 'the branch "Tree root A" is closed: the item is at the top level');
      bad.ok(!await shown(t, p.row(TB)), '"Tree branch B" is inside the closed branch');
      await openFold(t, p, TA);
      bad.ok(await shown(t, p.row(TB)), 'opening "Tree root A" shows "Tree branch B"');
      bad.ok(!await shown(t, p.row(TC)), '"Tree twig C" stays inside the closed branch "Tree branch B"');
      await typeFind(t, p, 'LEAF d');
      await t.until(`${seen(p.row(TD))} && !${seen(p.row(T5))} && !${seen(p.row(T4))}`, 'Find "LEAF d" shows "Tree leaf D" and hides the roots that do not match')
        .catch(e => bad.ok(false, e.message));
      for (const [row, name] of [[TA, 'Tree root A'], [TB, 'Tree branch B'], [TC, 'Tree twig C']]) bad.ok(await shown(t, p.row(row)), `"${name}" stays: a row below it matches`);
      bad.ok(await t.js(`${p.fold(TB)}.open && ${p.fold(TC)}.open`), 'the branches that hold the match are open');
      const count = await t.js(`${flat(p.count)} ?? ''`);
      const n = /^(\d+) of (\d+)$/.exec(count);
      bad.ok(n && Number(n[1]) >= 1 && Number(n[1]) < Number(n[2]) && await shown(t, p.count), `data-tree-count reads "n of N" with n below N: ${j(count)}`);
      await tickRow(t, p, TD);
      await t.until(`${flat(p.chosen)} === ${j(pathOfD)} && ${seen(p.chosen)}`, 'the line "Chosen" shows the path of "Tree leaf D"')
        .catch(async e => bad.ok(false, `${e.message}: ${j(await t.js(flat(p.chosen)))}`));
      bad.done();
      await t.submitted(() => t.click(p.move), 'Move', 200);
      assert.equal(await t.page(), itemUrl(id), 'Move goes back to the item page');
      assert.equal(await storedParent(id), TD, 'the item is stored under "Tree leaf D"');
    });

    // "[Cancel] restores only what the pop-over changed: the checked radio, the Find text and the folds". On the item page
    // the Parent pop-over has its own form, and while no other form of the page holds typed text its Cancel link reloads
    // the page (`ui.js`: "the link of a pop-over with its own form reloads the page, which is the whole undo"; §10.3
    // "Pop-over": Cancel "is a link to the same page"). So this cell proves the reload: a new document, which has the
    // radio, the empty Find text and the folds of the page as first drawn, and nothing written. The script's own path on
    // the item page is the next cell's.
    await check('parent.tree.cancel-restores-the-radio-the-find-text-and-the-folds', async () => {
      const {id} = m11Take('Tree mover');
      const t = await m11Tab('tree cancel');
      const p = itemTree;
      await t.go(itemUrl(id));
      const file = await m11File(id);
      const drawn = await treeState(t, p);
      await openPop(t, p);
      const before = await treeState(t, p);
      await openFold(t, p, TA);
      await typeFind(t, p, 'twig');
      await t.until(seen(p.row(TC)), 'Find "twig" shows "Tree twig C"');
      await tickRow(t, p, TC);
      const changed = await treeState(t, p);
      assert.ok(j(changed.ticked) !== j(before.ticked) && changed.find !== before.find && j(changed.folds) !== j(before.folds), 'the pop-over changed the radio, the Find text and the folds');
      await t.submitted(() => t.click(p.cancel), 'Cancel with no typed text elsewhere: the page is loaded again', 200);
      const bad = collect();
      bad.eq(await t.page(), itemUrl(id), 'Cancel loads the item page again');
      bad.eq(await treeState(t, p), drawn, 'the new page has the ticked radio, the empty Find text and the folds of the page as first drawn');
      bad.eq((await treeState(t, p)).find, '', 'the Find text is empty');
      if (!await t.js(`${p.pop}.open`)) await openPop(t, p);
      bad.eq(await treeState(t, p), before, 'opened again, the pop-over is as it was first opened');
      bad.ok(await shown(t, p.row(T5)), 'with the Find text gone the roots that did not match show again');
      bad.ok(!await shown(t, p.row(TB)), 'the branch "Tree root A" is closed again');
      bad.eq(posts(t, `/items/${id}/move`).length, 0, 'Cancel posts nothing');
      bad.eq(await m11File(id), file, 'Cancel writes nothing');
      bad.done();
    });

    // The same sentence on the script's own path: with typed text in another form of the item page a reload would lose
    // it, so Cancel stays on the page and puts back only what the pop-over changed (`ui.js`: "unless another form of the
    // page holds typed text that a reload would lose"; §10.3 "Pop-over": "with a script, also closes the panel and puts
    // the ticks back"). The typed text is in the Labels pop-over's "New label" field.
    await check('parent.tree.cancel-with-typed-text-elsewhere-restores-only-the-pop-over', async () => {
      const {id} = m11Take('Tree mover');
      const t = await m11Tab('tree cancel typed');
      const p = itemTree;
      await t.go(itemUrl(id));
      const file = await m11File(id);
      const loaded = await t.js('performance.timeOrigin');
      const labels = `${qa('main aside[data-side] details[data-pop]')}.find(d => d.querySelector('input[name=new]'))`;
      const newLabel = `${labels}.querySelector('input[name=new]')`;
      await t.click(`${labels}.querySelector(':scope > summary')`);
      await t.until(`${labels}.open`, 'the Labels pop-over opened');
      await t.click(newLabel);
      await t.type('typed-elsewhere');
      await t.until(`${newLabel}.value === 'typed-elsewhere'`, 'the "New label" field holds the typed text');
      // A click outside only closes the Labels pop-over (closed first, as its open panel moves the Parent row).
      await t.click(q('[data-item-body]'));
      await t.until(`!${labels}.open`, 'a click outside closes the Labels pop-over');
      assert.equal(await t.js(`${newLabel}.value`), 'typed-elsewhere', 'the closed Labels pop-over keeps the typed text');
      await openPop(t, p);
      const before = await treeState(t, p);
      await openFold(t, p, TA);
      await typeFind(t, p, 'twig');
      await t.until(seen(p.row(TC)), 'Find "twig" shows "Tree twig C"');
      await tickRow(t, p, TC);
      const changed = await treeState(t, p);
      assert.ok(j(changed.ticked) !== j(before.ticked) && changed.find !== before.find && j(changed.folds) !== j(before.folds), 'the pop-over changed the radio, the Find text and the folds');
      await t.click(p.cancel);
      await t.frames();
      const bad = collect();
      bad.eq(await t.js('performance.timeOrigin'), loaded, 'with typed text elsewhere Cancel stays on the page');
      bad.eq(await treeState(t, p), before, 'Cancel puts back the ticked radio, the Find text and the folds');
      bad.eq(await t.js(`${newLabel}.value`), 'typed-elsewhere', 'the typed text of the other form is not the pop-over\'s: Cancel keeps it');
      bad.eq(posts(t, /^\/items\//).length, 0, 'nothing is posted');
      bad.eq(await m11File(id), file, 'nothing is written');
      bad.done();
    });

    // "Esc in the field clears it and does nothing else"; "Esc and a click outside only close".
    await check('parent.tree.esc-and-a-click-outside-only-close', async () => {
      const {id} = m11Take('Tree mover');
      const t = await m11Tab('tree esc');
      const p = itemTree;
      await t.go(itemUrl(id));
      const file = await m11File(id);
      await openPop(t, p);
      await openFold(t, p, TA);
      await typeFind(t, p, 'twig');
      await t.until(seen(p.row(TC)), 'Find "twig" shows "Tree twig C"');
      await tickRow(t, p, TC);
      await t.click(p.find);
      await t.key('Escape');
      await t.frames();
      const bad = collect();
      bad.eq(await t.js(`${p.find}.value`), '', 'Esc in Find clears it');
      bad.ok(await t.js(`${p.pop}.open`), 'Esc in Find leaves the pop-over open');
      bad.eq((await treeState(t, p)).ticked, [TC], 'Esc in Find keeps the ticked radio');
      await t.until(seen(p.row(T5)), 'with Find empty the other rows show again').catch(e => bad.ok(false, e.message));
      const kept = await treeState(t, p);
      await t.tabTo(p.move, {max: 60});
      await t.key('Escape');
      await t.until(`!${p.pop}.open`, 'Esc closes the pop-over').catch(e => bad.ok(false, e.message));
      bad.eq(await treeState(t, p), kept, 'Esc keeps the radio, the Find text and the folds');
      await openPop(t, p);
      await t.click(q('h1'));
      await t.until(`!${p.pop}.open`, 'a click outside closes the pop-over').catch(e => bad.ok(false, e.message));
      bad.eq(await treeState(t, p), kept, 'a click outside keeps the radio, the Find text and the folds');
      bad.eq(posts(t, `/items/${id}/move`).length, 0, 'nothing is posted');
      bad.eq(await m11File(id), file, 'nothing is written');
      bad.done();
    });

    // §11 M11: "keyboard only" — Tab, Enter, typing and the arrow keys reach Find, a row and Move.
    await check('parent.tree.keyboard-only', async () => {
      const {id} = m11Take('Tree mover');
      const t = await m11Tab('tree keyboard');
      const p = itemTree;
      await t.go(itemUrl(id));
      await t.tabTo(p.summary, {max: 120});
      await t.key('Enter');
      await t.until(`${p.pop}.open`, 'Enter on the summary opens the pop-over');
      await t.tabTo(p.find, {max: 12});
      await t.type('leaf');
      await t.until(`${seen(p.row(TD))} && !${seen(p.row(T5))}`, 'Find "leaf" shows "Tree leaf D"');
      const onRadio = `(() => { const a = document.activeElement; return a?.matches('input[type=radio]') && ${p.root}.contains(a) ? a : null; })()`;
      await t.tabTo(onRadio, {max: 12});
      for (const key of [...Array(12).fill('ArrowDown'), ...Array(12).fill('ArrowUp')]) {
        if (await t.js(`${p.radio(TD)}.checked`)) break;
        await t.key(key);
      }
      assert.ok(await t.js(`${p.radio(TD)}.checked && document.activeElement === ${p.radio(TD)}`), 'the arrow keys reach and tick "Tree leaf D"');
      await t.until(`${flat(p.chosen)} === ${j(pathOfD)}`, 'the line "Chosen" shows the path of "Tree leaf D"');
      await t.tabTo(p.move, {max: 40});
      await t.submitted(() => t.key('Enter'), 'Move by Enter', 200);
      assert.equal(await t.page(), itemUrl(id), 'Move goes back to the item page');
      assert.equal(await storedParent(id), TD, 'the item is stored under "Tree leaf D"');
    });

    // §11 M11: "320 px still reaches Move".
    await check('parent.tree.320px-reaches-move', async () => {
      const {id} = m11Take('Tree mover');
      const t = await m11Tab('tree 320', {width: 320});
      const p = itemTree;
      await t.go(itemUrl(id));
      await openPop(t, p);
      await openFold(t, p, TA);
      await tickRow(t, p, TB);
      await t.reveal(p.move);
      const r = await t.rect(p.move);
      assert.ok(r && r.w > 0 && r.x >= 0 && r.right <= 320, `Move lies inside the 320 px window: ${j(r)}`);
      assert.equal(await t.js(`${p.move}.disabled`), false, 'Move is on');
      await t.submitted(() => t.click(p.move), 'Move at 320 px', 200);
      assert.equal(await storedParent(id), TB, 'the item is stored under "Tree branch B"');
    });

    // The suite's helper `chooseParent` (§11 M11, WP-161 line): it opens each closed fold around the row by its summary;
    // here the row really sits inside three closed branches. With `find`, the Find field opens them instead.
    await check('parent.tree.helper-opens-the-folds-around-a-row-in-a-closed-branch', async () => {
      const {id} = m11Take('Tree mover');
      const t = await m11Tab('tree helper');
      await t.go(itemUrl(id));
      assert.deepEqual(await foldsAround(t, itemTree, TD), [false, false, false], '"Tree leaf D" sits inside three closed branches');
      assert.equal(await chooseParent(t, id, TD, 'Tree leaf D'), 3, 'the helper opened the three folds by their summaries');
      assert.equal(await storedParent(id), TD, 'the item is stored under "Tree leaf D"');
    });
    await check('parent.tree.helper-with-find', async () => {
      const {id} = m11Take('Tree mover');
      const t = await m11Tab('tree helper find');
      assert.equal(await chooseParent(t, id, TC, 'Tree twig C', {find: 'twig c'}), 0, 'Find opened the branches that hold the match');
      assert.equal(await storedParent(id), TC, 'the item is stored under "Tree twig C"');
    });

    // "A Move to the parent the item already has … writes nothing and returns to the item page as after a move".
    await check('parent.tree.move-to-the-current-parent-writes-nothing', async () => {
      const {id} = m11Take('Tree mover');
      const t = await m11Tab('tree same parent');
      const p = itemTree;
      await t.go(itemUrl(id));
      const file = await m11File(id);
      const tree = await m11ItemsTree();
      assert.ok(tree.some(([path]) => path === `${id}.md`), `the items/ listing holds ${id}.md`);
      await openPop(t, p);
      assert.deepEqual((await treeState(t, p)).ticked, [''], '"Top level" is ticked: the item is at the top level');
      await t.submitted(() => t.click(p.move), 'Move to the same parent', 200);
      assert.equal(await t.page(), itemUrl(id), 'it returns to the item page');
      assert.equal(await m11File(id), file, 'the item file is unchanged, its place among its siblings too');
      const now = await m11ItemsTree();
      assert.deepEqual(now.map(([path]) => path), tree.map(([path]) => path), 'no path under items/ is added or removed');
      assert.deepEqual(now.filter(([path, hash], i) => hash !== tree[i]?.[1]).map(([path]) => path), [], 'no file under items/ changed its bytes');
    });

    // "A stale save (409) draws the item page again with the Parent pop-over open, `data-unsaved`, the chosen radio ticked
    // with its path open, the plain sentence and the current version beside it … nothing is written".
    await check('parent.tree.stale-move-keeps-the-choice', async () => {
      const {id} = m11Take('Tree mover');
      const a = await m11Tab('tree stale A'), b = await m11Tab('tree stale B');
      const p = itemTree;
      await a.go(itemUrl(id));
      const form = `${p.root}.closest('form')`;
      const version = `${form}.querySelector('[name=hash]')?.value`;
      const seenVersion = await a.js(version);
      await openPop(a, p);
      for (const fold of [TA, TB, TC]) await openFold(a, p, fold);
      await tickRow(a, p, TD);
      await chooseParent(b, id, TA, 'Tree root A');
      await a.submitted(() => a.click(p.move), 'the stale Move', 409);
      const bad = collect();
      bad.ok(await a.js(`${p.pop}.open`), 'the Parent pop-over is drawn open');
      bad.ok(await a.js(`${form}?.hasAttribute('data-unsaved')`), 'its form carries data-unsaved');
      bad.eq(await a.js(`[...${p.root}.querySelectorAll('input[type=radio]:checked')].map(b => b.value)`), [TD], 'the chosen row "Tree leaf D" is ticked');
      bad.eq(await foldsAround(a, p, TD), [true, true, true], 'the path to the chosen row is open');
      bad.ok(await a.js(`${version} !== ${j(seenVersion)}`), 'the form carries the current version');
      bad.eq(await storedParent(id), TA, 'nothing is written: the item stays where tab B put it');
      bad.done();
    });

    // §10.2 "(2) The editor page's Parent field": a value with the title of the ticked row (`data-tree-chosen="title"`,
    // its `title` the path of "Chosen"), a "Choose…" pop-over with the same tree and no "Wider view", its radios posted
    // with the page's one form.
    const editorForm = `${q('input[name=title]')}.form`;
    const editorSave = `[...${editorForm}.querySelectorAll('button[type=submit]')].find(b => !b.name && b.checkVisibility())`;
    const valueLine = `${editorForm}.querySelector('[data-tree-chosen="title"]')`;
    await check('parent.tree.editor.choose-and-save', async () => {
      const {id} = m11Take('Tree mover');
      const t = await m11Tab('tree editor');
      const p = editorTree;
      await t.go(`/items/${id}/edit`);
      await openPop(t, p);
      const bad = collect();
      bad.eq(await t.js(`!!${p.pop}.querySelector('a[href$="/move"]')`), false, 'the editor\'s pop-over has no "Wider view"');
      rowsFillTheList(bad, await t.js(treeRows(p.root)), 'the editor page\'s Parent pop-over at 1280px');
      await typeFind(t, p, 'leaf');
      await t.until(seen(p.row(TD)), 'Find "leaf" shows "Tree leaf D"');
      rowsFillTheList(bad, await t.js(treeRows(p.root)), 'the editor page\'s Parent pop-over at 1280px with Find "leaf"');
      await tickRow(t, p, TD);
      await t.until(`${flat(valueLine)} === 'Tree leaf D'`, 'the Parent value shows the title of the ticked row')
        .catch(async e => bad.ok(false, `${e.message}: ${j(await t.js(flat(valueLine)))}`));
      bad.eq(await t.js(`${valueLine}.getAttribute('title')`), pathOfD, 'its title is the path of "Chosen"');
      await t.key('Escape');
      await t.until(`!${p.pop}.open`, 'Esc closes the pop-over').catch(e => bad.ok(false, e.message));
      bad.eq((await treeState(t, p)).ticked, [TD], 'Esc only closes: "Tree leaf D" stays ticked');
      bad.done();
      await t.submitted(() => t.click(editorSave), 'Save', 200);
      assert.equal(await t.page(), itemUrl(id), 'Save goes to the item page');
      assert.equal(await storedParent(id), TD, 'the item is stored under "Tree leaf D"');
    });
    await check('parent.tree.editor.cancel-restores-only-the-pop-over', async () => {
      const {id} = m11Take('Tree mover');
      const t = await m11Tab('tree editor cancel');
      const p = editorTree;
      await t.go(`/items/${id}/edit`);
      const file = await m11File(id);
      const loaded = await t.js('performance.timeOrigin');
      await t.click(q('input[name=title]'));
      await t.key('End');
      await t.type(' typed');
      const title = await t.js(`${q('input[name=title]')}.value`);
      const value = await t.js(flat(valueLine));
      await openPop(t, p);
      const before = await treeState(t, p);
      await openFold(t, p, TA);
      await typeFind(t, p, 'twig');
      await t.until(seen(p.row(TC)), 'Find "twig" shows "Tree twig C"');
      await tickRow(t, p, TC);
      await t.until(`${flat(valueLine)} === 'Tree twig C'`, 'the Parent value follows the tick');
      await t.click(p.cancel);
      await t.frames();
      const bad = collect();
      bad.eq(await t.js('performance.timeOrigin'), loaded, 'the pop-over\'s Cancel stays on the editor page');
      bad.eq(await treeState(t, p), before, 'Cancel puts back the ticked radio, the Find text and the folds');
      bad.eq(await t.js(`${q('input[name=title]')}.value`), title, 'the typed title is not the pop-over\'s: Cancel keeps it');
      bad.eq(await t.js(flat(valueLine)), value, 'the Parent value names the restored row again');
      bad.eq(posts(t, /^\/items\//).length, 0, 'nothing is posted');
      bad.eq(await m11File(id), file, 'nothing is written');
      bad.done();
    });

    // The images of the Parent pop-over: from 1280 px "an overlay … so that nothing of the main column moves", and "the tree's
    // list scrolls inside the panel … so that [Move] and [Cancel] stay in view while the panel is open".
    const mainPlaces = t => t.js(`[...document.querySelectorAll('[data-item] *')].filter(e => !e.closest('[data-side]') && !e.querySelector('[data-side]') && e.offsetParent).slice(0, 80)
      .map(e => { let x = 0, y = 0; for (let n = e; n; n = n.offsetParent) { x += n.offsetLeft; y += n.offsetTop; } return [e.tagName, x, y, e.offsetWidth, e.offsetHeight]; })`);
    for (const width of [1280, 1920]) for (const scheme of SCHEMES) {
      await check(`parent.tree.look.${width}px.${scheme}`, async () => {
        const height = width === 1920 ? 1080 : 800;
        const t = await m11Tab(`tree look ${width} ${scheme}`, {width, height, scheme});
        const p = itemTree;
        await t.go(itemUrl(T3));
        const bad = collect();
        const before = await mainPlaces(t);
        bad.ok(before.length > 0, 'the main column has parts to measure');
        await openPop(t, p);
        bad.eq(await mainPlaces(t), before, 'nothing of the main column moves when the pop-over opens');
        rowsFillTheList(bad, await t.js(treeRows(p.root)), `the item page's Parent pop-over at ${width}px`);
        await typeFind(t, p, 'leaf');
        await t.until(seen(p.row(TD)), 'Find "leaf" shows "Tree leaf D"');
        rowsFillTheList(bad, await t.js(treeRows(p.root)), `the item page's Parent pop-over at ${width}px with Find "leaf"`);
        await tickRow(t, p, TD);
        for (const [what, part] of [['Move', p.move], ['Cancel', p.cancel]]) {
          const r = await t.rect(part);
          bad.ok(r && r.w > 0 && r.y >= 0 && r.bottom <= height && r.x >= 0 && r.right <= width, `${what} is in view while the panel is open: ${j(r)}`);
        }
        await t.shot(`m11-parent-tree-${width}-${scheme}`);
        bad.done();
      });
    }

    // §10.2 "A row is highlighted over its whole width, from the left edge of the list to the right", on the pages that
    // no other cell measures: the wider view `GET /items/{id}/move` at 900, 1280 and 1920 px (the whole tree as drawn,
    // then with the Find text "leaf", which opens the branches around "Tree leaf D"), and the new-item page's Parent
    // pop-over at 1280 px (below 1280 px it sits behind the details toggle). Neither posts anything.
    for (const width of [900, 1280, 1920]) {
      await check(`parent.tree.wide.rows-fill-the-list.${width}px`, async () => {
        const t = await m11Tab(`tree wide ${width}`, {width, height: width === 1920 ? 1080 : 844});
        const list = `document.querySelector('main [data-tree]')`;
        const bad = collect();
        await t.go(`/items/${T3}/move`);
        rowsFillTheList(bad, await t.js(treeRows(list)), `the wider view at ${width}px`);
        await t.go(`/items/${T3}/move?q=leaf`);
        bad.ok(await shown(t, `${list}.querySelector('li[data-tree-item="${TD}"]')`), 'the wider view with Find "leaf" shows "Tree leaf D"');
        rowsFillTheList(bad, await t.js(treeRows(list)), `the wider view at ${width}px with Find "leaf"`);
        bad.done();
      });
    }
    await check('parent.tree.new-item.rows-fill-the-list.1280px', async () => {
      const t = await m11Tab('tree new item');
      const p = editorTree;
      await t.go('/items/new?kind=todo');
      assert.ok(await t.js(`!!${p.pop}`), 'the new-item page has a pop-over with the tree');
      await openPop(t, p);
      const bad = collect();
      rowsFillTheList(bad, await t.js(treeRows(p.root)), 'the new-item page\'s Parent pop-over at 1280px');
      await typeFind(t, p, 'leaf');
      await t.until(seen(p.row(TD)), 'Find "leaf" shows "Tree leaf D"');
      rowsFillTheList(bad, await t.js(treeRows(p.root)), 'the new-item page\'s Parent pop-over at 1280px with Find "leaf"');
      bad.eq(posts(t, /^\/items/).length, 0, 'nothing is posted');
      bad.done();
    });

    // ---------------------------------------------------------------- stages.page: GET and POST /items/{id}/workflow, …/preview
    const stagePage = id => `/items/${id}/workflow`;
    const stageForm = `${q('input[name=needs_present]')}?.form`;
    // The cards a user sees that have a name field, in order; the blank card's name is "".
    const cardsJs = `${qa('input[name=stage_name]')}.map(i => i.closest('li')).filter(li => li?.checkVisibility())`;
    const cardNames = t => t.js(`${cardsJs}.map(li => li.querySelector('[name=stage_name]').value)`);
    const named = t => cardNames(t).then(names => names.filter(Boolean));
    const cardAt = i => `${cardsJs}.at(${i})`;
    const cardNamed = name => `${cardsJs}.find(li => li.querySelector('[name=stage_name]').value === ${j(name)})`;
    const saveStages = `[...${stageForm}.querySelectorAll('button')].filter(b => b.checkVisibility() && b.textContent.trim() === 'Save stages').at(-1)`;
    const addStage = `${stageForm}.querySelector('button[name=add_stage]')`;
    const rowButton = (card, action) => `${card}.querySelector('button[name=action][value=${action}]')`;
    const storedStages = async id => (await m11File(id)).split('[[todo.stages]]').slice(1).map(b => b.split(/\n\[/)[0]).map(b => ({
      id: /^id = "(.*)"$/m.exec(b)?.[1], name: /^name = "(.*)"$/m.exec(b)?.[1], status: /^status = "(.*)"$/m.exec(b)?.[1] ?? 'not_started',
      needs: JSON.parse(/^needs = (\[.*\])$/m.exec(b)?.[1] ?? '[]'),
    }));
    const rename = async (t, card, name) => {
      const field = `${card}.querySelector('[name=stage_name]')`;
      await t.click(field);
      await t.selectAll();
      await t.type(name);
      await t.until(`${field}.value === ${j(name)}`, `the name field holds ${j(name)}`);
    };
    const onboarding = ['Request Okta PAM OPA', 'Provision Slurm account', 'Send welcome mail'];

    // "the heading "Stages of TITLE" with "Back to item", the line "Started from workflow NAME. …" (`data-origin`), then
    // the editor of D42: the graph … beside the cards of the stages (name, needs options, up, down, remove, "Add stage")
    // … [Save stages] and [Cancel] (a link to the item). The form is one `form[data-draft]` with the item's `hash`, one
    // `was` per stage id that was drawn …; it has no description field"; "`POST` redirects to the item and the item's
    // stages are the draft's" (§11 M11); a stage kept by `id` keeps it.
    await check('stages.page.add-rename-need-save', async () => {
      const {id, title} = m11Take('Stage todo');
      const t = await m11Tab('stages add');
      const before = await storedStages(id);
      await t.go(stagePage(id));
      const bad = collect();
      bad.eq(await t.js(flat(q('h1'))), `Stages of ${title}`, 'the heading');
      bad.eq(await t.js(flat(q('[data-origin]'))), 'Started from workflow New user account. These stages belong to this todo; the workflow is not changed.', 'the line data-origin');
      bad.ok(await t.js(`[...document.querySelectorAll('main a')].some(a => a.textContent.trim() === 'Back to item' && a.getAttribute('href') === ${j(itemUrl(id))})`), '"Back to item" links to the item');
      bad.eq(await t.js(`${stageForm}.querySelector('a[data-cancel]')?.getAttribute('href')`), itemUrl(id), 'Cancel is a link to the item');
      bad.ok(await t.js(`${stageForm}.matches('form[data-draft]') && !!${stageForm}.querySelector('input[name=hash]')?.value`), 'one form[data-draft] with the item\'s hash');
      bad.eq(await t.js(`[...${stageForm}.querySelectorAll('input[name=was]')].map(i => i.value)`), before.map(s => s.id), 'one was per stage id drawn');
      bad.eq(await t.js(`[...${stageForm}.elements].filter(e => /description/.test(e.name)).length`), 0, 'no description field');
      bad.eq(await named(t), onboarding, 'a card for each stage');
      bad.ok(await shown(t, q('[data-dag]')), 'the graph is drawn');
      await rename(t, cardAt(0), 'Request access');
      await t.click(addStage);
      await t.until(`${cardsJs}.filter(li => li.querySelector('[name=stage_name]').value).length === 4`, '"Add stage" adds a card');
      const added = cardAt(3);
      await rename(t, added, 'Badge photo');
      const need = `[...${added}.querySelectorAll('input[name=need]')].find(b => b.closest('label').textContent.includes('Request access'))`;
      bad.ok(await t.js(`!!${need}`), 'the new card offers "Request access" as a need');
      bad.done();
      await t.click(`${need}.closest('label')`);
      await t.until(`${need}.checked`, 'the need is ticked');
      await t.submitted(() => t.click(saveStages), 'Save stages', 200);
      assert.equal(await t.page(), itemUrl(id), 'Save goes to the item');
      const after = await storedStages(id);
      const stored = collect();
      stored.eq(after.map(s => s.name), ['Request access', ...onboarding.slice(1), 'Badge photo'], 'the item\'s stages are the draft\'s');
      stored.eq(after[0]?.id, before[0].id, 'the renamed stage keeps its id');
      stored.eq(after[3]?.needs, [after[0]?.id], '"Badge photo" needs "Request access"');
      stored.ok(/^workflow = "onboarding"$/m.test(await m11File(id)), 'the todo still names the workflow it started from');
      stored.done();
    });

    // "the list "What saving does" (`data-effects`, rewritten by the preview), the box `drop` where a stage with a status
    // other than `not_started` or with a note goes ("Drop STAGE, which has a note"; native `required` while it is shown)";
    // "a save that drops a stage with a status or a note without `drop` is 422 and writes nothing, with it it writes"; "a
    // removed stage takes its status and note and the needs that named it with it" (§11 M11).
    const typedLast = 'Send the welcome mail';
    // A save that drops "Request Okta PAM OPA" (it has a status and a note) without `drop`: "422 and writes nothing", the
    // page again with the draft (`want`: the named cards), `data-unsaved`, and the box `drop` asked for.
    const refusedWithoutDrop = async (t, id, want, file) => {
      const drop = `${stageForm}?.querySelector('input[name=drop]')`;
      const bad = collect();
      bad.eq(await t.page(), stagePage(id), 'the stage page is drawn again');
      bad.ok(await t.js(`!!${stageForm}?.hasAttribute('data-unsaved')`), 'the form carries data-unsaved');
      bad.eq(await named(t), want, 'the draft is drawn again: the typed names, the removed stage still removed');
      bad.ok(await t.js(`!!${drop}?.required && !${drop}.checked && ${drop}.checkVisibility()`), 'the box drop is asked for: shown, required, not ticked');
      const sentence = await t.js(`${flat(q('[role=alert]'))} ?? ''`);
      bad.ok(sentence.toLowerCase().includes('tick the box to drop') && sentence.includes('Request Okta PAM OPA'), `the sentence asks for the box: ${j(sentence)}`);
      bad.eq(await m11File(id), file, 'the refused save writes nothing: the item file is byte-identical');
      bad.done();
    };
    await check('stages.page.remove-with-drop', async () => {
      const {id} = m11Take('History todo');
      const t = await m11Tab('stages drop');
      const before = await storedStages(id);
      assert.equal(before[0]?.status, 'in_progress', 'browser.rs started the first stage');
      await t.go(stagePage(id));
      const drops = qa('input[name=drop]');
      const bad = collect();
      bad.eq(await t.js(`${drops}.length`), 0, 'no box drop while no stage goes');
      await t.click(rowButton(cardAt(0), 'remove'));
      await t.until(`${drops}.length === 1 && ${drops}[0].checkVisibility()`, 'the preview draws the box drop').catch(e => bad.ok(false, e.message));
      bad.ok(posts(t, `/items/${id}/workflow/preview`).length >= 1, 'the draft went to the preview');
      bad.ok(await t.js(`!!${drops}[0]?.required`), 'the box is required while it is shown');
      const label = await t.js(`${flat(`${drops}[0]?.closest('label')`)} ?? ''`);
      bad.ok(label.startsWith('Drop Request Okta PAM OPA, which '), `the box says "Drop STAGE, which …": ${j(label)}`);
      const effects = await t.js(`${flat(q('[data-effects]'))} ?? ''`);
      bad.ok(!effects.includes('Nothing is removed') && effects.includes('Request Okta PAM OPA'), `"What saving does" names the stage that goes: ${j(effects)}`);
      bad.done();
      assert.deepEqual(await named(t), onboarding.slice(1), 'the draft without the first stage');
      await rename(t, cardAt(1), typedLast);
      const file = await m11File(id);
      const loaded = await t.js('performance.timeOrigin');
      // The browser's own check stops the click: the form is invalid and the browser puts the focus on the box.
      await t.click(saveStages);
      await t.until(`!${stageForm}.checkValidity() && document.activeElement === ${drops}[0]`, 'the native check stops Save and focuses the box drop');
      assert.equal(posts(t, `/items/${id}/workflow`).length, 0, 'Save with the box not ticked posts nothing: the box is required');
      assert.equal(await t.js('performance.timeOrigin'), loaded, 'the page stays: no navigation');
      // Past the browser's check, the server refuses the same form: 422, the draft again, nothing written.
      await t.js(`(${stageForm}).noValidate = true`);
      await t.submitted(() => t.click(saveStages), 'Save stages without drop', 422);
      await refusedWithoutDrop(t, id, [onboarding[1], typedLast], file);
      await t.click(`${drops}[0].closest('label')`);
      await t.until(`${drops}[0].checked`, 'the box is ticked');
      await t.submitted(() => t.click(saveStages), 'Save stages', 200);
      assert.equal(await t.page(), itemUrl(id), 'Save goes to the item');
      const after = await storedStages(id);
      assert.deepEqual(after.map(s => s.name), [onboarding[1], typedLast], 'the first stage is removed and the typed name is saved');
      assert.deepEqual(after.map(s => s.needs), [[], [before[1].id]], 'the needs that named it go with it');
    });

    // "`POST …/preview` writes nothing and answers the fragment with the effects list" (§11 M11); the graph is the draft's.
    await check('stages.page.preview-writes-nothing', async () => {
      const {id} = m11Take('Stage todo');
      const t = await m11Tab('stages preview');
      await t.go(stagePage(id));
      const file = await m11File(id);
      const name = 'Provision the account';
      await rename(t, cardAt(1), name);
      const bad = collect();
      await t.until(`(${q('[data-dag]')}?.outerHTML ?? '').includes(${j(name)})`, 'the graph is drawn again with the typed name').catch(e => bad.ok(false, e.message));
      bad.ok(posts(t, `/items/${id}/workflow/preview`).some(r => r.status === 200), 'the preview answered 200');
      bad.ok(await shown(t, q('[data-effects]')), '"What saving does" is still there');
      bad.eq(posts(t, `/items/${id}/workflow`).length, 0, 'nothing is saved');
      bad.eq(await m11File(id), file, 'the preview writes nothing');
      bad.done();
    });

    // "stale (409): the page again with the typed draft, the current status of every kept stage, the current hash beside it,
    // `data-unsaved`, a stage that exists in the item and not in `was` put back as a card marked "added elsewhere", a kept
    // card whose name, needs or place differ from the item now marked "In the item now: named X …" (the differing parts
    // only; the sentence says how many cards are marked …)"; nothing is written.
    await check('stages.page.stale-save-keeps-the-draft', async () => {
      const {id} = m11Take('Stage todo');
      const a = await m11Tab('stages stale A'), b = await m11Tab('stages stale B');
      await a.go(stagePage(id)); await b.go(stagePage(id));
      const version = `${stageForm}.querySelector('input[name=hash]').value`;
      const seenVersion = await a.js(version);
      await rename(b, cardAt(1), 'Renamed in B');
      await b.click(addStage);
      await b.until(`${cardsJs}.filter(li => li.querySelector('[name=stage_name]').value).length === 4`, '"Add stage" adds a card in B');
      await rename(b, cardAt(3), 'Added in B');
      await b.submitted(() => b.click(saveStages), 'B saves', 200);
      const written = await m11File(id);
      await rename(a, cardAt(0), 'Typed in A');
      await a.submitted(() => a.click(saveStages), 'the stale save', 409);
      const bad = collect();
      bad.eq(await a.page(), stagePage(id), 'the page is drawn again');
      bad.ok(await a.js(`${stageForm}.hasAttribute('data-unsaved')`), 'the form carries data-unsaved');
      bad.eq(await a.js(`${cardAt(0)}.querySelector('[name=stage_name]').value`), 'Typed in A', 'the typed draft is kept');
      bad.ok(await a.js(`${version} !== ${j(seenVersion)}`), 'the current hash is beside the draft');
      bad.ok(await a.js(`(${flat(cardNamed('Added in B'))} ?? '').toLowerCase().includes('added elsewhere')`), 'the stage that B added is put back as a card marked "added elsewhere"');
      const second = await a.js(`${flat(cardAt(1))} ?? ''`);
      bad.ok(second.includes('In the item now: named Renamed in B'), `the card that B renamed says "In the item now: named Renamed in B": ${j(second.slice(0, 240))}`);
      const marked = await a.js(`${cardsJs}.filter(li => li.textContent.includes('In the item now:')).length`);
      const sentence = await a.js(`${flat(q('[role=alert]'))} ?? ''`);
      bad.ok(marked >= 1 && sentence.includes(`${marked} card${marked === 1 ? ' is' : 's are'} marked`), `the sentence says how many cards are marked (${marked}): ${j(sentence)}`);
      bad.eq(await m11File(id), written, 'the stale save writes nothing');
      bad.done();
    });

    // "no script: the workflow editor's no-script form (each action posts the form and the server draws it again), Save the
    // last button"; "a blank name removes the stage" is how a card's name typed into the blank card becomes a stage.
    await check('stages.page.without-javascript', async () => {
      const {id} = m11Take('Stage todo');
      const t = await m11Tab('stages nojs', {script: false});
      await t.go(stagePage(id));
      const file = await m11File(id);
      const bad = collect();
      bad.ok(!await shown(t, addStage), 'the script\'s "Add stage" is not shown');
      const add = `${stageForm}.querySelector('button[name=action][value=add]')`;
      bad.ok(await shown(t, add), 'the form\'s own "+ Add stage" is shown');
      await rename(t, cardAt(-1), 'Nojs stage');
      const step = async (button, what, want) => {
        await t.submitted(() => t.click(button), what, 200);
        bad.eq(await t.js('location.pathname'), stagePage(id), `${what}: the server draws the page again`);
        bad.eq(await named(t), want, `${what}: the cards`);
      };
      await step(add, '+ Add stage', [...onboarding, 'Nojs stage']);
      await step(rowButton(cardNamed('Nojs stage'), 'up'), 'Move stage 4 up', [onboarding[0], onboarding[1], 'Nojs stage', onboarding[2]]);
      await step(rowButton(cardAt(0), 'remove'), 'Remove stage 1', [onboarding[1], 'Nojs stage', onboarding[2]]);
      await step(`${stageForm}.querySelector('button[name=action][value=draw]')`, 'Draw again', [onboarding[1], 'Nojs stage', onboarding[2]]);
      // The first stage of `onboarding` carries a note, so the server draws the box `drop` for it.
      const drop = `${stageForm}.querySelector('input[name=drop]')`;
      bad.ok(await t.js(`!!${drop}?.required && ${drop}.checkVisibility()`), 'without a script the server draws the required box drop');
      bad.eq(await m11File(id), file, 'no action writes');
      bad.eq(await t.js(`[...${stageForm}.querySelectorAll('button')].filter(b => b.checkVisibility()).at(-1)?.textContent.trim()`), 'Save stages', 'Save is the last button');
      bad.done();
      const loaded = await t.js('performance.timeOrigin');
      await t.click(saveStages);
      await t.until(`!${stageForm}.checkValidity() && document.activeElement === ${drop}`, 'the native check stops Save and focuses the box drop');
      assert.equal(await t.js('performance.timeOrigin'), loaded, 'Save with the box not ticked posts nothing: the box is required');
      // The test drives the browser past its own check (the page runs no script); the server refuses the same form.
      await t.js(`(${stageForm}).noValidate = true`);
      await t.submitted(() => t.click(saveStages), 'Save stages without drop', 422);
      await refusedWithoutDrop(t, id, [onboarding[1], 'Nojs stage', onboarding[2]], file);
      await t.click(`${drop}.closest('label')`);
      await t.until(`${drop}.checked`, 'the box drop is ticked');
      await t.submitted(() => t.click(saveStages), 'Save stages', 200);
      assert.equal(await t.page(), itemUrl(id), 'Save goes to the item');
      assert.deepEqual((await storedStages(id)).map(s => s.name), [onboarding[1], 'Nojs stage', onboarding[2]], 'the item\'s stages are the draft\'s');
    });

    // "the new-item page (a second submit button "Create and edit stages" posting `then=stages`, for a todo; the workflow
    // select … gets a last choice "None, my own stages" (value `-` …))"; "the stage page of the new todo says "These stages
    // belong to this todo." with `data-origin` and no "Started from"" (§11 M11); the todo "has no `workflow` key and one
    // stage "Done""; "a todo with one stage: the stage's "✕" is disabled".
    let ownStages = 0;
    await check('stages.page.own-stages-from-the-new-item-page', async () => {
      const title = `Own stages todo ${String(++ownStages).padStart(2, '0')}`;
      const t = await m11Tab('stages own');
      await t.go('/items/new?kind=todo');
      const select = q('select[name=workflow]');
      const then = q('button[name=then][value=stages]');
      const bad = collect();
      bad.eq(await t.js(`(o => o && [o.value, o.textContent.trim()])(${select}?.options[${select}.options.length - 1])`), ['-', 'None, my own stages'], 'the last choice of the workflow select');
      bad.eq(await t.js(`${flat(then)} ?? null`), 'Create and edit stages', 'the second submit button');
      bad.done();
      await t.click(q('input[name=title]'));
      await t.type(title);
      await choose(t, select, 'None, my own stages');
      await t.submitted(() => t.click(then), 'Create and edit stages', 200);
      const page = await t.page();
      const made = /^\/items\/([0-9A-Z]{26})\/workflow$/.exec(page);
      assert.ok(made, `then=stages sends the new todo to its stage page: ${page}`);
      const text = await m11File(made[1]);
      const own = collect();
      own.eq(await t.js(flat(q('[data-origin]'))), 'These stages belong to this todo.', 'the line data-origin');
      own.ok(!await t.js(`document.body.innerText.includes('Started from')`), 'no "Started from"');
      own.eq(await named(t), ['Done'], 'the one stage "Done"');
      own.eq(await t.js(`${rowButton(cardAt(0), 'remove')}?.disabled`), true, 'the only stage\'s ✕ is disabled');
      own.ok(text.includes(`title = ${j(title)}`), 'the stored title');
      own.ok(!/^workflow = /m.test(text), 'the todo has no workflow key');
      own.done();
    });

    // "States: a todo with one stage: the stage's "✕" is disabled" — while the page is open, too.
    await check('stages.page.the-only-stage-cannot-be-removed', async () => {
      const {id} = m11Take('One stage todo');
      const t = await m11Tab('stages only');
      await t.go(stagePage(id));
      const remove = rowButton(cardAt(0), 'remove');
      const bad = collect();
      bad.eq(await named(t), ['Done'], 'one stage');
      bad.eq(await t.js(`${remove}.disabled`), true, 'the ✕ of the only stage is disabled when the page is drawn');
      await rename(t, cardAt(0), 'Done and dusted');
      await t.frames();
      bad.eq(await t.js(`${remove}.disabled`), true, 'the ✕ of the only stage stays disabled after its name is typed');
      bad.done();
    });

    // "a note: 404 with the sentence "only a todo has stages"".
    await check('stages.page.a-note-is-404', async () => {
      const t = await m11Tab('stages note');
      await t.go(stagePage(N2), 404);
      assert.ok((await t.js('document.body.innerText')).includes('only a todo has stages'), 'the sentence "only a todo has stages"');
    });

    // "Reached from the item page's Stages section (a "Stages" header line with the origin, "Started from workflow NAME" or,
    // for a todo with no workflow, "Own stages", and the button "Edit stages"), the editor page's details column (a row
    // "Stages — N stages" with the link "Edit stages", for a todo that exists)".
    await check('stages.page.reached-from-the-item-and-the-editor', async () => {
      const {id: own} = m11Take('One stage todo');
      const t = await m11Tab('stages links');
      const link = id => `[...document.querySelectorAll('main a')].find(a => a.getAttribute('href') === ${j(stagePage(id))})`;
      // The item page's Stages header line is the line that holds "Edit stages"; its text without the button is the origin.
      const headerLine = id => `(a => a && [...a.parentElement.children].filter(e => e !== a).map(e => e.textContent.replace(/\\s+/g, ' ').trim()).join(' '))(${link(id)})`;
      // The editor's row is the one whose label (its first part) reads "Stages"; its parts' texts, in order.
      const editorRow = id => `(a => { for (let n = a?.parentElement; n; n = n.parentElement) if (n.firstElementChild?.textContent.trim() === 'Stages') return [...n.children].map(e => e.textContent.replace(/\\s+/g, ' ').trim()); return null; })(${link(id)})`;
      const bad = collect();
      await t.go(itemUrl(T1));
      bad.eq(await t.js(`${flat(link(T1))} ?? null`), 'Edit stages', 'the item page has "Edit stages"');
      bad.eq(await t.js(headerLine(T1)), 'Started from workflow New user account', 'the Stages header line says "Started from workflow New user account"');
      await t.go(`/items/${T1}/edit`);
      bad.eq(await t.js(`${flat(link(T1))} ?? null`), 'Edit stages', 'the editor has "Edit stages"');
      bad.eq(await t.js(editorRow(T1)), ['Stages', '3 stages', 'Edit stages'], 'the editor\'s row "Stages — 3 stages" holds the link');
      await t.go(itemUrl(own));
      bad.eq(await t.js(`${flat(link(own))} ?? null`), 'Edit stages', 'a todo with its own stages has "Edit stages"');
      bad.eq(await t.js(headerLine(own)), 'Own stages', 'its Stages header line says "Own stages"');
      bad.done();
    });

    // The images of the stage page, with the box `drop` shown (T1's first stage is done and has a note). Nothing is saved.
    for (const width of [1280, 1920]) for (const scheme of SCHEMES) {
      await check(`stages.page.look.${width}px.${scheme}`, async () => {
        const height = width === 1920 ? 1080 : 800;
        const t = await m11Tab(`stages look ${width} ${scheme}`, {width, height, scheme});
        await t.go(stagePage(T1));
        const file = await m11File(T1);
        const bad = collect();
        bad.ok(await shown(t, q('[data-dag]')), 'the graph is drawn');
        bad.eq(await named(t), onboarding, 'a card for each stage');
        await t.shot(`m11-stage-page-${width}-${scheme}-top`);
        await t.click(rowButton(cardAt(0), 'remove'));
        await t.until(`${qa('input[name=drop]')}.length === 1`, 'the box drop').catch(e => bad.ok(false, e.message));
        await t.reveal(saveStages);
        bad.ok(await shown(t, saveStages), '"Save stages" is shown');
        await t.shot(`m11-stage-page-${width}-${scheme}`);
        bad.eq(posts(t, stagePage(T1)).length, 0, 'nothing is posted to save');
        bad.eq(await m11File(T1), file, 'nothing is saved: the item file is unchanged');
        bad.done();
      });
    }
  }

  // ------------------------------------------------------------ summary and teardown
  clearTimeout(watchdog);
  for (const t of [...allTabs]) await t.close();
  chrome.kill();
  await chromeClosed;
  await rm(profile, {recursive: true, force: true, maxRetries: 8, retryDelay: 100});
  if (cspKinds.size) {
    console.log('CSP table: real inputs that produced a violation (size/scheme/pointer/editor)');
    for (const [k, v] of cspKinds) if (v.length) console.log(`  ${k}: ${v.join(', ')}`);
  }
  console.log(`NOTE pool notes used: editor ${nextPool.editor - 1} of ${pools.editor.size}, nojs ${nextPool.nojs - 1} of ${pools.nojs.size}, csp ${nextPool.csp - 1} of ${pools.csp.size}`);
  if (REPEAT > 1) console.log(`NOTE BROWSER_REPEAT=${REPEAT}: every selected check ran ${REPEAT} times, named "name #i"`);
  const passed = results.filter(r => r.ok).length;
  console.log(`${passed} of ${results.length} checks passed; ${failedNames.length} failed; ${knownRed.length} known red`);
  // The first line of the error beside the reason: a known red that fails for another reason than its finding shows here.
  for (const [n, reason, why] of knownRed) console.log(`  KNOWN-RED ${n}: ${reason}\n      failed with: ${why}`);
  for (const n of knownGreen) console.log(`  NOTE known red but passed: ${n}`);
  for (const n of failedNames) console.log(`  FAILED ${n}`);
  let noCheckRan = false;
  if (results.length === 0) {
    if (skipped.length) console.log(`no check ran for BROWSER_ONLY ${only}: it selects only cells that are skipped on this system: ${skipped.join('; ')}`);
    else { noCheckRan = true; console.log(`FAILED: no check ran${only ? `: BROWSER_ONLY ${only} matches no check` : ''}`); }
  }
  process.exit(failedNames.length || noCheckRan ? 1 : 0);

}

if (process.argv[2].endsWith('.json')) await m9(JSON.parse(await readFile(process.argv[2], 'utf8')));
else await legacyV11(...process.argv.slice(2));
