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

import {markdown, markdownLanguage} from '@codemirror/lang-markdown';
import {parseCode} from '@lezer/markdown';
import {styleTags, tags} from '@lezer/highlight';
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
function fenceParser(info) {
  // Rust char::is_whitespace uses White_Space (includes NEL, excludes BOM).
  const [, word] = /^\p{White_Space}*\{?\.?([^\p{White_Space}{},]*)/u.exec(info);
  return languages.get(word.replace(/[A-Z]/g, c => c.toLowerCase()))?.parser ?? null;
}

export const editorMarkdown = markdown({
  base: markdownLanguage,
  extensions: [
    // Lezer passes the entire CodeInfo. CodeMirror's codeLanguages strips a JS-whitespace suffix.
    parseCode({codeParser: fenceParser}),
    {props: [styleTags({'FencedCode/CodeText': tags.content})]},
  ],
});
