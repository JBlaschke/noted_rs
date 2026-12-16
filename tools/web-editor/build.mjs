import {build} from 'esbuild';
import {mkdir, writeFile} from 'node:fs/promises';
import {brotliCompressSync, constants, gzipSync} from 'node:zlib';

const out = '../../crates/noted-server/assets/editor.js';
const result = await build({
  entryPoints: ['src/editor.js'], outfile: out, write: false, bundle: true,
  format: 'iife', globalName: 'NotedEditor', target: ['chrome110', 'firefox110', 'safari16'],
  minify: true, legalComments: 'none', charset: 'utf8', sourcemap: false, metafile: true,
});
const bytes = result.outputFiles[0].contents;
// The default match strategy differs between upstream Node's zlib and system zlib.
const gzip = gzipSync(bytes, {level: 9, strategy: constants.Z_FILTERED});
gzip[9] = 255; // OS-independent header (mtime is already zero).
await mkdir('../../crates/noted-server/assets', {recursive: true});
await writeFile(out, bytes);
await writeFile(out + '.gz', gzip);
await writeFile(out + '.br', brotliCompressSync(bytes, {params: {[constants.BROTLI_PARAM_QUALITY]: 11}}));
await writeFile('meta.json', JSON.stringify(result.metafile));
