import {vim, Vim} from '@replit/codemirror-vim';

export const handlers = new WeakMap();
export function vimExtension() { return vim({status: true}); }

const save = cm => handlers.get(cm.cm6)?.onSave();
Vim.defineEx('write', 'w', save);
Vim.defineEx('wq', 'wq', save);
Vim.defineEx('xit', 'x', save);
Vim.defineEx('quit', 'q', (cm, params) => {
  const force = /^\s*!/.test(params.argString || '');
  const mount = handlers.get(cm.cm6);
  if (mount?.onQuit(force) === false) {
    // Let Vim close its command input and return focus before replacing the dialog.
    queueMicrotask(() => {
      if (handlers.get(cm.cm6) === mount) {
        cm.openNotification(document.createTextNode('unsaved changes · :w saves · :q! discards'));
      }
    });
  }
});
