import {EditorView, ViewPlugin} from '@codemirror/view';
import {Prec} from '@codemirror/state';
import {vim, Vim, getCM} from '@replit/codemirror-vim';

export const handlers = new WeakMap();

// The bundled mapping `S` → `VdO` leaves line-wise Visual mode and does nothing there; `R` changes
// the selected lines in every Visual mode, and `S` is the same command.
Vim.noremap('S', 'R', 'visual');

// The package binds Enter (`<CR>`, which is `j^`) in Normal mode only. In Visual mode it is `+`, the
// motion, as in Vim.
Vim.noremap('<CR>', '+', 'visual');

// Enter and Backspace outside Insert mode are Vim's keys (`<CR>` and `<BS>`: the caret moves, no
// text changes). The editor's own keymap, which runs before the package's key handler, would insert
// a line break and delete a character. A soft keyboard's Enter arrives as the text "\n", which the
// package reads as a key it does not know; it is given the same key.
export const outsideInsert = view => { const state = getCM(view)?.state.vim; return !!state && !state.insertMode; };

const normalKey = (name, key) => ({key: name, run: view => {
  const cm = getCM(view);
  if (!outsideInsert(view) || cm.state.vim.expectLiteralNext) return false;
  Vim.handleKey(cm, key, 'user');
  return true;
}});
export const vimKeys = [normalKey('Enter', '<CR>'), normalKey('Backspace', '<BS>')];

// The browser's own line break would be read back from the DOM after the fact (past the last
// character of the text it comes out as two line breaks), so it is cancelled and given as the key;
// the input handler is for an event that cannot be cancelled.
const enterKey = view => {
  const cm = getCM(view);
  if (!outsideInsert(view) || cm.state.vim.expectLiteralNext) return false;
  Vim.handleKey(cm, '<CR>', 'user');
  return true;
};
const softEnter = [
  EditorView.domEventHandlers({beforeinput(event, view) {
    const type = event.inputType;
    const lineBreak = type === 'insertLineBreak' || type === 'insertParagraph' || (type === 'insertText' && /^[\r\n]+$/.test(event.data ?? ''));
    if (!lineBreak || !event.cancelable || event.isComposing || view.composing || !enterKey(view)) return false;
    event.preventDefault();
    return true;
  }}),
  Prec.highest(EditorView.inputHandler.of((view, from, to, text) => text === '\n' && enterKey(view))),
];

// A text composition (an IME, or a soft keyboard that composes) outside Insert mode would be read by
// Vim as commands while the browser has already put its steps into the text. It starts Insert mode
// first, as `c` does over a Visual selection (`R` over whole lines: the package's `c` there joins
// the line that follows) and as `i` does otherwise, and then runs as it does in Insert mode. `r` and,
// in Visual mode, any pending key keep their own handling; another pending key is cancelled first.
// Over a selection that spans lines the browser has removed the text before this event, so the
// selection is already empty while Vim still holds its Visual one: Visual mode is left at the caret
// and nothing is changed again. A dead key (`^`, `~`, a backtick on some layouts) starts a
// composition too, but the package reads it as a key and so does the editor: when the key down
// before the composition is `Dead`, nothing is done here.
let lastKey = null;
const composeInInsert = EditorView.domEventHandlers({
  keydown(event) { lastKey = event.key; return false; },
  pointerdown() { lastKey = null; return false; },
  compositionend() { lastKey = null; return false; },
  compositionstart(event, view) {
    const dead = lastKey === 'Dead';
    lastKey = null;
    const cm = getCM(view), state = cm?.state.vim;
    if (dead || !state || state.insertMode || state.expectLiteralNext) return false;
    const pending = state.inputState.keyBuffer.length > 0;
    if (pending && state.visualMode) return false;
    if (pending) Vim.handleKey(cm, '<Esc>', 'user');
    if (state.visualMode && view.state.selection.main.empty) {
      const {head} = view.state.selection.main;
      Vim.exitVisualMode(cm);
      Vim.handleKey(cm, 'i', 'user');
      view.dispatch({selection: {anchor: head}});
      return false;
    }
    Vim.handleKey(cm, state.visualLine ? 'R' : state.visualMode ? 'c' : 'i', 'user');
    return false;
  },
});

// The Vim package's own paste listener inserts after the caret and leaves Insert mode on, also over
// a Visual selection. There the paste replaces the selected text (the whole lines in line-wise
// Visual mode) and leaves Visual mode; a cut leaves Visual mode too. Normal and Insert mode, and
// Visual-block mode, keep the package's behaviour.
const visualClipboard = ViewPlugin.define(view => {
  const inVisual = () => {
    const cm = getCM(view), state = cm?.state.vim;
    return state?.visualMode && !state.visualBlock && !state.insertMode ? {cm, state} : null;
  };
  // Capture phase on the target: it runs before the Vim package's own listener, which would
  // already have entered Insert mode.
  const paste = event => {
    const v = inVisual();
    if (!v || view.state.readOnly) return;
    event.stopImmediatePropagation();
    event.preventDefault();
    let insert = event.clipboardData?.getData('text/plain');
    if (!insert) return;
    let {from, to} = view.state.selection.main;
    if (v.state.visualLine) {
      const {anchor, head} = v.cm.listSelections()[0];
      from = view.state.doc.line(Math.min(anchor.line, head.line) + 1).from;
      to = view.state.doc.line(Math.max(anchor.line, head.line) + 1).to;
      insert = insert.replace(/\r?\n$/, '');
    }
    Vim.exitVisualMode(v.cm);
    view.dispatch({changes: {from, to, insert}, selection: {anchor: from + Math.max(0, view.state.toText(insert).length - 1)},
      scrollIntoView: true, userEvent: 'input.paste'});
  };
  const cut = () => {
    const v = inVisual();
    // After the cut has read the selection: a microtask would run between this listener and CodeMirror's.
    if (v) setTimeout(() => Vim.exitVisualMode(v.cm), 0);
  };
  view.contentDOM.addEventListener('paste', paste, true);
  view.contentDOM.addEventListener('cut', cut, true);
  return {destroy() {
    view.contentDOM.removeEventListener('paste', paste, true);
    view.contentDOM.removeEventListener('cut', cut, true);
  }};
});

// A command key from a soft keyboard (`:`) reaches Vim as text, and after handling it the package
// ends the composition by calling `view.focus()`, which pulls the focus back from the command line
// that the key has just opened and closes it. That one call, made while Vim reads a text input
// outside Insert mode, leaves the focus where it is when it is in a field of the editor's own panel
// (the command line, the search field); every other `view.focus()` does what it is asked to. The
// flag is set by an input handler ahead of the package's and cleared when the call stack is empty.
// A soft keyboard's Enter can arrive in that field as a line break of text, which a one-line field
// drops; the field reads only a key, so it is given the key.
let readingText = false;
const readsText = Prec.highest(EditorView.inputHandler.of((view, from, to, text) => {
  if (outsideInsert(view) && text.length === 1) {
    readingText = true;
    queueMicrotask(() => { readingText = false; });
  }
  return false;
}));
const keepPrompt = ViewPlugin.define(view => {
  const focus = view.focus;
  const inPrompt = target => target && target !== view.contentDOM && target.tagName === 'INPUT' && view.dom.contains(target);
  view.focus = () => {
    if (readingText && inPrompt(view.root.activeElement)) return;
    focus.call(view);
  };
  const enter = event => {
    const {target} = event;
    const lineBreak = event.inputType === 'insertLineBreak' || event.inputType === 'insertParagraph'
      || (event.inputType === 'insertText' && /[\r\n]/.test(event.data ?? ''));
    if (!inPrompt(target) || !lineBreak) return;
    event.preventDefault();
    target.dispatchEvent(new KeyboardEvent('keydown', {key: 'Enter', code: 'Enter', keyCode: 13, which: 13, bubbles: true, cancelable: true}));
  };
  view.dom.addEventListener('beforeinput', enter, true);
  return {destroy() {
    delete view.focus;
    view.dom.removeEventListener('beforeinput', enter, true);
  }};
});

export function vimExtension() { return [softEnter, readsText, visualClipboard, composeInInsert, keepPrompt, vim({status: true})]; }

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
