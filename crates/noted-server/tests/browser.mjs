// Chrome's pipe transport uses NUL-delimited DevTools messages on descriptors 3 and 4.
import assert from 'node:assert/strict';
import {spawn} from 'node:child_process';
import {mkdir, readFile, rm, writeFile} from 'node:fs/promises';
import {setTimeout as delay} from 'node:timers/promises';

const [origin, profile, output, bodyId, bodyFile] = process.argv.slice(2);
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
  const tabs = [...document.querySelectorAll('main ~ nav[aria-label=Dashboard] a')].filter(el => el.checkVisibility());
  const main = document.querySelector('main');
  return {checkboxes, coarse: matchMedia('(pointer:coarse)').matches, width: document.documentElement.scrollWidth, overflow: main.scrollWidth - main.clientWidth,
    undersized: controls.flatMap((el,i) => {
      const {width,height} = rects[i], min = matchMedia('(pointer:coarse)').matches ? 44 : 24;
      return width < min || height < min ? [[el.tagName, el.name || el.textContent.trim().slice(0,60), width,height]] : [];
    }),
    tabs: tabs.length === (location.pathname === '/login' || innerWidth >= 900 ? 0 : 5) && tabs.every(a => {const r = a.getBoundingClientRect(); return a.contains(document.elementFromPoint(r.x+r.width/2,r.y+r.height/2))}),
    fonts: controls.filter(el => el.matches('input,select,textarea')).every(el => parseFloat(getComputedStyle(el).fontSize) >= 16)};
})()`;
const item = '/items/01M9SY6DNVZS8JAG15ZS5YMNRZ';
const action = `${item}/stages/p7m2xa`;
const select = `document.querySelector('form[action="${action}"] select')`;
const hash = `document.querySelector('form[data-draft] [name=hash]').value`;
const failures = new Set();
const capture = new Map([['/board','board'],[item,'item'],['/todos','todos'],['/tree','tree'],[item+'/edit','edit']]);
try {
  await mkdir(output, {recursive: true});
  const phone = await tab();
  await phone.send('Emulation.setScriptExecutionDisabled', {value: true});
  await phone.go('/login');
  await phone.js(`document.querySelector('[name=name]').value='browser'; document.querySelector('[name=password]').value='fake-invalid'; document.querySelector('button').click()`);
  await phone.until(`document.querySelector('[role=alert]') && document.readyState === 'complete'`);
  assert.ok(await phone.js(`document.querySelector('[name=name]').value === 'browser' && document.querySelector('[name=password]').value === ''`));
  await phone.js(`document.querySelector('[name=name]').value='browser'; document.querySelector('[name=password]').value='fake-test-password'; document.querySelector('button').click()`);
  await phone.until(`location.pathname === '/tree' && document.readyState === 'complete'`);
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
        for (const path of ['/login', '/board', '/tree', '/todos', '/search?q=account', '/workflows', '/workflows/new-user-account', '/sync', item + '/edit', item]) {
          await phone.go(path);
          if (capture.has(path) && ((width === 390 && touch) || (width === 1280 && !touch))) {
            const {data} = await phone.send('Page.captureScreenshot');
            await writeFile(`${output}/${capture.get(path)}-${width}-${scheme}.png`, Buffer.from(data, 'base64'));
          }
          if (path === '/tree') {
            const row = await phone.js(`(() => {
              const title = document.querySelector('nav[aria-label="Item tree"] a[href="${item}"]');
              const t = (innerWidth < 768 ? title.firstElementChild : title).getBoundingClientRect(), m = title.nextElementSibling.getBoundingClientRect();
              return {sameLine: Math.abs(t.y+t.height/2-m.y-m.height/2) < 1,
                below: m.top >= t.bottom && Math.abs(t.x-m.x) < 1};
            })()`);
            assert.ok(width >= 768 ? row.sameLine : row.below, `tree row at ${width}px: ${JSON.stringify(row)}`);
            if (touch && width < 768) {
              const tall = await phone.js(`(() => {
                document.querySelectorAll('[data-tree-node]').forEach(el => el.open = true);
                return [...document.querySelectorAll('.tree-row')].filter(row => {
                  const box = row.closest('summary') || row;
                  const css = getComputedStyle(box);
                  const limit = 2 * parseFloat(css.lineHeight) + parseFloat(css.paddingTop) + parseFloat(css.paddingBottom) + parseFloat(css.borderBottomWidth);
                  return box.getBoundingClientRect().height > limit + 1;
                }).map(row => row.textContent);
              })()`);
              assert.deepEqual(tall, [], `tree row height at ${width}px: ${tall}`);
              const offCentre = await phone.js(`(() => {
                const centre = rect => rect.top + rect.height / 2;
                return [...document.querySelectorAll('.tree-row')].filter(row => {
                  if ([...row.querySelector('.tree-meta').children].some(el => el.checkVisibility())) return false;
                  const text = document.createRange();
                  text.selectNodeContents(row.querySelector('.tree-title span'));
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
              if (Math.abs(indent) > 1) failures.add(`breadcrumb text at ${width}px indented by ${indent}px`);
            }
          }
          if (path === '/todos') assert.equal(await phone.js(`getComputedStyle(document.querySelector('[data-advance-form] button')).whiteSpace`), 'nowrap');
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
  await phone.js(`const childForm = document.querySelector('form[action="/items"]'); childForm.closest('details').open=true;
    childForm.elements.title.value='Native child'; childForm.querySelector('button').click()`);
  await phone.until(`[...document.querySelectorAll('main a')].some(el => el.textContent === 'Native child')`);
  await phone.js(`const add = document.querySelector('[data-stages] button[value=add]'); add.form.elements.text.value='Final check'; add.click()`);
  await phone.until(`document.querySelector('[role=checkbox][aria-label="Final check"]')`);
  await phone.js(`document.querySelector('[role=checkbox][aria-label="Final check"]').click()`);
  await phone.until(`document.querySelector('[role=checkbox][aria-label="Final check"][aria-checked=true]')`);
  const nativeButton = `document.querySelector('form[action="${nativePath}/advance"] button')`;
  // v1.1 also advanced from the board; its cards of v1.2 move through "Move to" (checked in the M9 group).
  for (const path of ['/todos?view=open']) {
    if (path === '/board') {
      await phone.go(nativePath);
      await phone.js(`document.querySelector('[role=checkbox]').click()`);
      await phone.until(`document.querySelector('[role=checkbox][aria-checked=false]')`);
    }
    await phone.go(path);
    if (path === '/todos?view=open') {
      assert.equal(await phone.js('innerWidth'), 1280);
      const rows = await phone.js(`[...document.querySelectorAll('[data-live=todos] [data-item]')].map(row => {
        const title = row.querySelector('h2 a'), state = row.querySelector('h2').nextElementSibling;
        const text = document.createRange();
        text.selectNodeContents(title);
        return {path:title.pathname, lines:text.getClientRects().length, badge:state.firstElementChild.getBoundingClientRect().left,
          meta:state.nextElementSibling.getBoundingClientRect().left, action:row.querySelector('[data-advance-form] button').getBoundingClientRect().right};
      })`);
      assert.ok(rows.length > 1 && rows.find(row => row.path === nativePath)?.lines > 1);
      for (const edge of ['badge', 'meta', 'action']) {
        const positions = rows.map(row => row[edge]);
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
  await list.go('/todos?view=open');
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
  await list.go('/todos?view=active');
  const card = `document.querySelector('[data-item="${item.split('/').pop()}"]')`;
  await list.until(card);
  await edit.go(item + '/edit');
  const observed = await edit.js(hash);
  await edit.js(`const title=document.querySelector('[name=title]'); title.value='Browser draft'; title.dispatchEvent(new Event('input',{bubbles:true}))`);
  await phone.send('Emulation.setScriptExecutionDisabled', {value: false});
  await phone.go('/items/new?kind=note');
  await phone.until(`document.querySelector('button[value=configure]')?.hidden`);
  await phone.js(`const f=document.querySelector('[data-draft]'); f.elements.title.value='Keep title'; f.elements.body.value='Keep body'; f.elements.kind.value='todo'; f.elements.kind.dispatchEvent(new Event('change',{bubbles:true}))`);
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
  await list.until(`${card} === null`);
  assert.equal(await phone.js('performance.timeOrigin'), timeOrigin);
  assert.ok(await phone.js(`Array.from(document.querySelectorAll('[data-item] input[name=hash]')).every(el => el.value === ${select}.form.elements.hash.value && el.value !== '${observed}')`));
  assert.equal(await phone.js(`document.querySelector('[data-stages] progress').value`), 2);
  // The tree roll-up is now on the Tree page rather than in an item sidebar.
  const tree = await tab();
  await tree.go('/tree');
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
  await phone.js(`const confirm = [...document.querySelectorAll('[data-item-actions] details')].find(d => d.querySelector('summary').textContent.includes('Delete')); confirm.open = true;
    const stageEdit = document.querySelector('[data-stage-controls]'); stageEdit.closest('[data-stage-row]').open = true; stageEdit.open = true;
    const note = stageEdit.querySelector('form input[name=text]');
    note.value = 'Inline draft'; note.dispatchEvent(new Event('input', {bubbles:true}));
    window.fetch = get; window.releaseRefresh()`);
  await phone.until(`document.querySelector('[role=status]').textContent.includes('changed elsewhere')`);
  assert.ok(await phone.js(`note.isConnected && note.value === 'Inline draft' && confirm.open && confirm.isConnected && confirm.querySelector('[name=hash]').value === note.form.elements.hash.value && ${select}.value === 'done'`));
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
  const last = `document.querySelector('[data-item-values] dd:last-child time').dateTime`;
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
  await phone.go('/todos?view=open');
  await phone.js(`const filter = document.querySelector('[name=q]'); filter.value = 'Pending filter';
    filter.dispatchEvent(new Event('input', {bubbles:true}));
    document.querySelector('form[action="${simple}/advance"] button').click()`);
  await phone.until(`!document.querySelector('[data-item="${simple.split('/').pop()}"]')`);
  assert.equal(await phone.js(`document.querySelector('[name=q]').value`), 'Pending filter');

  await list.go('/todos?view=open');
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
  await list.go('/todos?view=open');
  const formAction = await list.js(`[...document.querySelectorAll('[data-live=todos] [data-item]')]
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
}
assert.equal(failures.size, 0, [...failures].join('\n'));
