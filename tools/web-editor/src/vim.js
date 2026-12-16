import {vim, Vim} from '@replit/codemirror-vim';

export const handlers = new WeakMap();
export function vimExtension() { return vim({status: true}); }

const save = cm => handlers.get(cm.cm6)?.onSave();
Vim.defineEx('write', 'w', save);
Vim.defineEx('wq', 'wq', save);
Vim.defineEx('xit', 'x', save);
Vim.defineEx('quit', 'q', (cm, params) => {
  const force = /^\s*!/.test(params.argString || '');
  if (handlers.get(cm.cm6)?.onQuit(force) === false) {
    cm.openNotification(document.createTextNode('unsaved changes · :w saves · :q! discards'));
  }
});
