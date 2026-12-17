import {vim, Vim, getCM} from '@replit/codemirror-vim';

export const handlers = new WeakMap();
export function vimExtension() { return vim({status: true}); }

/** Put a freshly mounted Vim editor in Insert mode at its carried selection, which stays selected. */
export function startInsert(view) {
  const cm = getCM(view);
  if (!cm?.state.vim) return;
  const {anchor, head} = view.state.selection.main;
  if (cm.state.vim.visualMode) Vim.exitVisualMode(cm);
  if (!cm.state.vim.insertMode) Vim.handleKey(cm, 'i', 'user');
  view.dispatch({selection: {anchor, head}});
}

const save = cm => handlers.get(cm.cm6)?.onSave();
Vim.defineEx('write', 'w', save);
Vim.defineEx('wq', 'wq', save);
Vim.defineEx('xit', 'x', save);
Vim.defineEx('quit', 'q', (cm, params) => {
  const force = /^\s*!/.test(params.argString || '');
  const view = cm.cm6;
  // Let Vim finish the command and restore focus before the form can unmount the
  // editor or the notification can replace the command input.
  queueMicrotask(() => {
    if (handlers.get(view)?.onQuit(force) === false && handlers.has(view)) {
      cm.openNotification(document.createTextNode('unsaved changes · :w saves · :q! discards'));
    }
  });
});
