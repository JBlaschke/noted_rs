import {readFile, writeFile} from 'node:fs/promises';
import {dirname, resolve} from 'node:path';
import {fileURLToPath} from 'node:url';

const root = dirname(fileURLToPath(import.meta.url));
const meta = JSON.parse(await readFile('meta.json', 'utf8'));
const bundled = [];
const packages = new Map();
for (const output of Object.values(meta.outputs)) {
  for (const file of Object.keys(output.inputs)) {
    const m = file.match(/node_modules\/((?:@[^/]+\/)?[^/]+)/);
    if (m) packages.set(m[1], true);
  }
}
const byText = new Map();
for (const name of [...packages.keys()].sort()) {
  const dir = resolve(root, 'node_modules', name);
  const pkg = JSON.parse(await readFile(`${dir}/package.json`, 'utf8'));
  let text = null;
  for (const candidate of ['LICENSE', 'LICENSE.md', 'LICENSE.txt', 'license', 'COPYING']) {
    try { text = await readFile(`${dir}/${candidate}`, 'utf8'); break; } catch {}
  }
  if (text === null) throw Error(`no licence file in ${name}`);
  bundled.push(`${name}@${pkg.version}`);
  const key = text.trim();
  if (!byText.has(key)) byText.set(key, []);
  byText.get(key).push(`${name}@${pkg.version} (${pkg.license})`);
}
let out = 'The editor bundle (crates/noted-server/assets/editor.js) contains the following packages.\n' +
  'Each group of packages is covered by the licence text below it.\n';
for (const [text, names] of byText) out += `\n${'='.repeat(78)}\n${names.join('\n')}\n${'-'.repeat(78)}\n${text}\n`;
const licences = resolve(root, 'licenses/two-face');
out += '\nEmbedded two-face syntax and theme data\n\n';
for (const file of ['README', 'syntaxes.txt', 'themes.txt']) out += await readFile(resolve(licences, file), 'utf8');
await writeFile('../../THIRD_PARTY_NOTICES', out);
await writeFile('bundled.txt', bundled.sort().join('\n') + '\n');
console.log(`${bundled.length} bundled packages, ${byText.size} distinct package licence texts`);
