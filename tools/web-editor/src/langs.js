import {StreamLanguage} from '@codemirror/language';
import {rust} from '@codemirror/lang-rust';
import {python} from '@codemirror/lang-python';
import {cpp} from '@codemirror/lang-cpp';
import {javascript} from '@codemirror/lang-javascript';
import {html} from '@codemirror/lang-html';
import {css} from '@codemirror/lang-css';
import {json} from '@codemirror/lang-json';
import {yaml} from '@codemirror/lang-yaml';
import {sql} from '@codemirror/lang-sql';
import {julia} from '@codemirror/legacy-modes/mode/julia';
import {shell} from '@codemirror/legacy-modes/mode/shell';
import {toml} from '@codemirror/legacy-modes/mode/toml';
import {diff} from '@codemirror/legacy-modes/mode/diff';

import {markdownLanguage} from '@codemirror/lang-markdown';
import {java} from '@codemirror/lang-java';
import {lua} from '@codemirror/legacy-modes/mode/lua';

const rows = [
  ["rust", ["rs"], rust().language],
  ["python", ["py", "python3"], python().language],
  ["c", ["h"], cpp().language],
  ["cpp", ["c++", "cc", "cxx", "hpp", "hh", "cuda", "cu", "cuh"], cpp().language],
  ["javascript", ["js", "jsx", "mjs", "node"], javascript({jsx: true}).language],
  ["typescript", ["ts", "tsx"], javascript({jsx: true, typescript: true}).language],
  ["html", ["htm", "xml"], html().language],
  ["css", [], css().language],
  ["json", ["jsonc", "json5"], json().language],
  ["yaml", ["yml"], yaml().language],
  ["sql", ["postgres", "postgresql", "psql", "pgsql"], sql().language],
  ["julia", ["jl"], StreamLanguage.define(julia)],
  ["shell", ["sh", "bash", "zsh", "console", "sh-session"], StreamLanguage.define(shell)],
  ["toml", [], StreamLanguage.define(toml)],
  ["diff", ["patch"], StreamLanguage.define(diff)],
  ["markdown", ["md"], markdownLanguage],
  ["java", [], java().language],
  ["lua", [], StreamLanguage.define(lua)],
];

const languages = new Map();
for (const [name, aliases, language] of rows) {
  for (const key of [name, ...aliases]) languages.set(key, language);
}
export function codeLanguages(info) {
  const word = info.trimStart().replace(/^\{?\.?/, '').split(/[\s{},]/, 1)[0];
  return languages.get(word.toLowerCase());
}
