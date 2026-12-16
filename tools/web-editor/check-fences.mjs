// Exercise the mounted Java grammar through the same Markdown parser as the editor.
import assert from 'node:assert/strict';
import {editorMarkdown} from './src/langs.js';

for (const [info, expected] of [
  ['java\u0085more', 'ClassDeclaration'],
  ['\u0085{.JaVa, echo=false}', 'ClassDeclaration'],
  ['.JAVA\u3000more', 'ClassDeclaration'],
  ['java\ufeffmore', 'FencedCode'],
  ['\ufeff{.JAVA}', 'FencedCode'],
  ['{.JaVa\ufeff}', 'FencedCode'],
  ['{ java}', 'FencedCode'],
  ['', 'FencedCode'],
  ['unknown', 'FencedCode'],
]) {
  const doc = ['```' + info, 'class Sample {}', '```'].join('\n');
  const tree = editorMarkdown.language.parser.parse(doc);
  const name = tree.resolveInner(doc.indexOf('Sample') + 1);
  assert.equal(name.parent.name, expected, JSON.stringify(info));
}
