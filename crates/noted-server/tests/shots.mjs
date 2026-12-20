// Usage: node shots.mjs URL OUTPUT --v12  (signed-in copy of store-v12)
// Or: node shots.mjs URL OUTPUT 'name|/path|width|height[|dark][|touch][|open=Summary text][|click=Button text][|pops]' ...
// Repeat open= to open several named disclosures. open=* opens all disclosures in the main content except the pop-overs
// (`details[data-pop]`), which lie over each other. `pops` adds one shot per pop-over of the page, each opened alone
// (NAME-pop-N.png). `click=` presses the button with that text once the scripts have added it (a drawer's button).
// Example: node shots.mjs http://127.0.0.1:7890 target/dashboard-screenshots 'tree-phone|/tree|390|844|dark|touch'
// Use a running loopback noted server on a disposable store. Set CHROME_BIN to override Chrome's location.
import {join} from 'node:path';
import {tmpdir} from 'node:os';
import {spawn} from 'node:child_process';
import {mkdir, mkdtemp, rm, writeFile} from 'node:fs/promises';

const [origin, out, ...specs] = process.argv.slice(2);
const t1 = '/items/01M8RQKSEG0000000000000002';
const fixtureMatrix = specs.length === 1 && specs[0] === '--v12';
if (fixtureMatrix) {
  specs.pop();
  const t3 = '/items/01M8RQKVD00000000000000004';
  for (const [name, path] of Object.entries({board: '/board', items: '/items', 'items-todo': '/items?kind=todo&state=open&sort=due',
    peek: `/items?kind=todo&sort=title&open=${t3.slice(7)}`, labels: '/labels', label: '/labels/hpc', t1, t3, edit: `${t1}/edit`,
    stage: `${t1}/stages/s20001/text`, workflows: '/workflows', workflow: '/workflows/onboarding'})) {
    // The phone only "still works" in M10; 900 and 1100 are the desktop layout's edges; 1280 and 1920 are looked at first.
    for (const [width, height] of [[320,720], [390,844], [900,900], [1100,900], [1280,900], [1920,1080]]) {
      for (const tone of ['light','dark']) {
        const pops = (width === 1280 && tone === 'light') || (width === 1920 && tone === 'dark') ? '|pops' : '';
        specs.push(`${name}-${width}-${tone}|${path}|${width}|${height}|open=*${tone === 'dark' ? '|dark' : ''}${width < 600 ? '|touch' : ''}${pops}`);
      }
    }
  }
  // The editor page's details drawer (900 to 1279 px), open.
  for (const tone of ['light','dark']) specs.push(`edit-1100-${tone}-drawer|${t1}/edit|1100|900|click=Details${tone === 'dark' ? '|dark' : ''}`);
}
if (!out || !specs.length) throw Error('expected URL OUTPUT and at least one shot; see usage at top');
const shots = specs.map(spec => {
  const [name, path, w, h, ...flags] = spec.split('|');
  const width = Number(w), height = Number(h);
  if (!name || /[/\\]/.test(name) || !path?.startsWith('/') || new URL(path, origin).origin !== new URL(origin).origin ||
      ![width, height].every(n => Number.isSafeInteger(n) && n > 0) || flags.some(f => !['dark','touch','pops'].includes(f) && !/^(open|click)=.+$/.test(f))) {
    throw Error(`invalid shot: ${spec}`);
  }
  return {name, url: new URL(path, origin).href, width, height, dark: flags.includes('dark'), touch: flags.includes('touch'), pops: flags.includes('pops'),
    open: flags.filter(f => f.startsWith('open=')).map(f => f.slice(5)), click: flags.filter(f => f.startsWith('click=')).map(f => f.slice(6))};
});
await mkdir(out, {recursive: true});
const profile = await mkdtemp(join(tmpdir(), 'noted-shots-'));
const chrome = spawn(process.env.CHROME_BIN || '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome', [
  '--headless', '--remote-debugging-pipe', `--user-data-dir=${profile}`, '--disable-background-networking',
  '--no-first-run', '--disable-component-update', '--disable-sync', '--no-proxy-server', '--hide-scrollbars',
  '--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1, EXCLUDE localhost', 'about:blank'
], {stdio: ['ignore', 'ignore', 'ignore', 'pipe', 'pipe']});
const closed = new Promise(resolve => chrome.once('close', resolve));
const pending = new Map();
let loaded;
function failed(error) {
  for (const settle of pending.values()) settle({error: {message: error.message}});
  loaded?.reject(error);
}
chrome.on('error', failed);
chrome.stdio[3].on('error', failed);
chrome.on('exit', () => failed(Error('Chrome exited')));
let serial = 0;
let buffer = '';
chrome.stdio[4].setEncoding('utf8').on('data', chunk => {
  const parts = (buffer + chunk).split('\0');
  buffer = parts.pop();
  for (const part of parts) {
    const packet = JSON.parse(part);
    pending.get(packet.id)?.(packet);
    if (packet.method === 'Page.loadEventFired') loaded?.resolve();
  }
});
function call(method, params = {}, sessionId) {
  const id = ++serial;
  return new Promise((resolve, reject) => {
    const timeout = setTimeout(() => reject(Error(`timeout: ${method}`)), 15000);
    pending.set(id, packet => {
      clearTimeout(timeout);
      pending.delete(id);
      if (packet.error) reject(Error(JSON.stringify(packet.error)));
      else resolve(packet.result);
    });
    chrome.stdio[3].write(JSON.stringify({id, method, params, sessionId}) + '\0');
  });
}
try {
  const {targetId} = await call('Target.createTarget', {url: 'about:blank'});
  const {sessionId} = await call('Target.attachToTarget', {targetId, flatten: true});
  const send = (method, params) => call(method, params, sessionId);
  await send('Page.enable');
  const overflow = [];
  const evaluate = async expression => {
    const {result, exceptionDetails} = await send('Runtime.evaluate', {returnByValue: true, awaitPromise: true, expression});
    if (exceptionDetails) throw Error(exceptionDetails.exception?.description || exceptionDetails.text);
    return result.value;
  };
  const frames = () => evaluate('new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r)))');
  const capture = async name => {
    await frames();
    const {data} = await send('Page.captureScreenshot', {format: 'png'});
    const file = join(out, `${name}.png`);
    await writeFile(file, Buffer.from(data, 'base64'));
    console.log(file);
  };
  for (const {name, url, width, height, dark, touch, open, click, pops} of shots) {
    await send('Emulation.setDeviceMetricsOverride', {width, height, deviceScaleFactor: 1, mobile: touch});
    await send('Emulation.setTouchEmulationEnabled', {enabled: touch});
    await send('Emulation.setEmulatedMedia', {features: [{name: 'prefers-color-scheme', value: dark ? 'dark' : 'light'}]});
    let timeout;
    const ready = new Promise((resolve, reject) => {
      loaded = {resolve, reject};
      timeout = setTimeout(() => reject(Error(`timeout loading ${url}`)), 15000);
    });
    try {
      await Promise.all([ready, send('Page.navigate', {url}).then(result => {
        if (result.errorText) throw Error(`${url}: ${result.errorText}`);
      })]);
    } finally {
      clearTimeout(timeout);
      loaded = null;
    }
    const {result, exceptionDetails} = await send('Runtime.evaluate', {returnByValue: true, expression: `(() => {
      const opened = [];
      for (const name of ${JSON.stringify(open)}) {
        const scope = name === '*' ? document.querySelector('main') : document;
        const matches = [...(scope?.querySelectorAll('details > summary:first-of-type') || [])].filter(s =>
          name === '*' ? !s.closest('details[data-pop]') : s.textContent.trim().replace(/\\s+/g, ' ') === name);
        if (!matches.length && name !== '*') throw Error('missing disclosure: ' + name);
        for (const summary of matches) {
          for (let d = summary.closest('details'); d; d = d.parentElement?.closest('details')) d.open = true;
          opened.push(summary.textContent.trim());
        }
      }
      return {url: location.href, status: performance.getEntriesByType('navigation')[0].responseStatus, opened};
    })()`});
    if (exceptionDetails) throw Error(`${url}: ${exceptionDetails.exception?.description || exceptionDetails.text}`);
    const requested = new URL(url), landed = new URL(result.value.url);
    if (landed.origin !== requested.origin || (landed.pathname === '/login' && requested.pathname !== '/login') ||
        (fixtureMatrix && landed.href !== requested.href)) throw Error(`${url}: redirected to ${landed.href}`);
    console.log(`${name}: HTTP ${result.value.status}, opened ${JSON.stringify(result.value.opened)}`);
    if (width === 320) {
      const {result} = await send('Runtime.evaluate', {expression: `document.documentElement.scrollWidth === 320 &&
        document.querySelector('main').scrollWidth === document.querySelector('main').clientWidth`});
      if (!result.value) overflow.push(name);
    }
    for (const text of click) {
      // The scripts add a drawer's button after the load; wait for it, then press it.
      const pressed = await evaluate(`(async () => {
        for (let i = 0; i < 100; ++i) {
          const button = [...document.querySelectorAll('button')].find(b => b.textContent.trim() === ${JSON.stringify(text)} && b.checkVisibility());
          if (button) { button.click(); return true; }
          await new Promise(r => setTimeout(r, 30));
        }
        return false; })()`);
      if (!pressed) throw Error(`${url}: no button ${text}`);
    }
    await capture(name);
    if (pops) {
      const count = await evaluate(`document.querySelectorAll('main details[data-pop], header details[data-pop]').length`);
      for (let i = 0; i < count; ++i) {
        const label = await evaluate(`(() => { const all = [...document.querySelectorAll('main details[data-pop], header details[data-pop]')];
          for (const d of all) d.open = false;
          const pop = all[${i}]; for (let d = pop; d; d = d.parentElement?.closest('details')) d.open = true;
          (pop.querySelector(':scope > :not(summary)') || pop).scrollIntoView({block: 'nearest', inline: 'nearest'});
          return pop.querySelector(':scope > summary').textContent.trim().replace(/\\s+/g, ' ').slice(0, 40); })()`);
        console.log(`${name}-pop-${i + 1}: ${JSON.stringify(label)}`);
        await capture(`${name}-pop-${i + 1}`);
      }
    }
  }
  if (overflow.length) throw Error(`horizontal scroll at 320px: ${overflow.join(', ')}`);
} finally {
  chrome.kill();
  await closed;
  await rm(profile, {recursive: true, force: true, maxRetries: 8, retryDelay: 100});
}
