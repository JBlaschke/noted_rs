import {EditorView, ViewPlugin, keymap} from '@codemirror/view';
import {Prec} from '@codemirror/state';
import {vim, Vim, getCM, CodeMirror} from '@replit/codemirror-vim';

export const handlers = new WeakMap();

// The bundled mapping `S` → `VdO` leaves line-wise Visual mode and does nothing there; `R` changes
// the selected lines in every Visual mode, and `S` is the same command.
Vim.noremap('S', 'R', 'visual');

// The package binds Enter (`<CR>`, which is `j^`) in Normal mode only. In Visual mode it is `+`, the
// motion, as in Vim.
Vim.noremap('<CR>', '+', 'visual');

// Outside Insert mode a key that the Vim package binds goes to the package before any keymap of the
// editor: the keymaps share one key handler, which stands where the first of them does (the save
// keymap, at the highest precedence), so CodeMirror's default keymap would otherwise make Enter a
// line break, Backspace a deletion, and on macOS Ctrl-D a deletion and Ctrl-O a line break. A key
// that the package does not bind (it answers false) falls through and keeps the editor's meaning;
// keys with Alt or Meta (Cmd-Z, Cmd-F, the Alt-arrows) and Ctrl-S always stay the editor's. Insert
// mode is not touched.
export const outsideInsert = view => { const state = getCM(view)?.state.vim; return !!state && !state.insertMode; };

// Keys that this handler has already given to the package: the package's own handler, which runs
// later for a key that was not taken, must not read the same event a second time (a pending
// operator that the first reading cancelled would be gone, and the key would act on its own).
const given = new WeakSet();
const keyFromEvent = Vim.vimKeyFromEvent;
Vim.vimKeyFromEvent = (event, vimState) => (given.has(event) ? undefined : keyFromEvent(event, vimState));

// The keys that Vim takes outside Insert mode and that the editor's keymaps would otherwise use as
// editing keys: Enter, Backspace, Delete and Ctrl-A, B, D, E, F, N, O, P, R, U, V, Y. While a command
// waits for a character (`r`, `f`, `t`, ...) or an operator is pending (`d`, `c`, `y`, ...), such a key
// must not edit and must not be read as the character: it cancels the command and does nothing
// else, except the three that are motions in Vim (Backspace `h`, Ctrl-N `j`, Ctrl-P `k`), which an
// operator takes as the package does (`d<BS>` is `dh`).
const takenKey = event => event.ctrlKey ? /^[abdefnopruvy]$/i.test(event.key) : ['Enter', 'Backspace', 'Delete'].includes(event.key);
const motionKey = event => event.key === 'Backspace' || (event.ctrlKey && /^[np]$/i.test(event.key));
// A command that waits for a register or a mark name (`"`, `@`, `q`, `m`, `'`, backtick, with a count
// before it) is half-typed as well; a complete register prefix (`"a`) is not, and neither is `z`, whose
// `z<CR>` is a command of its own. The package keeps no list of these that it exports.
const waitsForName = state => state.expectLiteralNext || /^\d*["@qm'`]$/.test(state.inputState.keyBuffer.join(''));
// A cancel made while a macro is recorded is recorded as the `<Esc>` that ends the command in the
// package, so that the macro replays it as a cancel; the package does not see the key itself.
const cancelPending = cm => {
  const state = cm.state.vim;
  state.inputState = new state.inputState.constructor();
  state.expectLiteralNext = false;
  const macro = Vim.getVimGlobalState_().macroModeState;
  if (macro.isRecording && !macro.isPlaying) Vim.getRegisterController().getRegister(macro.latestRegister).pushText('<Esc>');
  CodeMirror.signal(cm, 'vim-command-done');
};

const vimFirst = Prec.highest(EditorView.domEventHandlers({keydown(event, view) {
  const cm = getCM(view), state = cm?.state.vim, plugin = cm?.state.vimPlugin;
  if (!state || !plugin || state.insertMode || event.isComposing) return false;
  if (event.altKey || event.metaKey || ['Dead', 'Process', 'Unidentified'].includes(event.key)) return false;
  if (event.ctrlKey && event.key.toLowerCase() === 's') return false;
  if (takenKey(event) && (waitsForName(state) || (state.inputState.operator && !motionKey(event)))) {
    cancelPending(cm);
    event.preventDefault();
    return true;
  }
  if (state.expectLiteralNext) return false;
  plugin.lastKeydown = event.key;
  plugin.useNextTextInput = false;
  const input = state.inputState;
  const pending = input.keyBuffer.length > 0 || !!input.operator || input.prefixRepeat.length > 0;
  let taken = !!plugin.handleKey(event, view);
  given.add(event);
  // A named or control key that ends a half-typed command (`d` then Enter) cancels it, as in Vim,
  // and does not act on its own.
  if (!taken && pending && (event.key.length > 1 || event.ctrlKey)) { event.preventDefault(); taken = true; }
  return taken;
}}));

// A soft keyboard's Enter arrives as the text "\n", which the package reads as a key it does not
// know; it is given the same key as the hardware Enter.
// The browser's own line break would be read back from the DOM after the fact (past the last
// character of the text it comes out as two line breaks), so it is cancelled and given as the key;
// the input handler is for an event that cannot be cancelled.
const enterKey = view => {
  const cm = getCM(view);
  if (!outsideInsert(view)) return false;
  if (waitsForName(cm.state.vim) || cm.state.vim.inputState.operator) cancelPending(cm);
  else Vim.handleKey(cm, '<CR>', 'user');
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
// The last key down in each editor, for the dead-key rule above (kept per view).
const lastKeys = new WeakMap();
const composeInInsert = [
  ViewPlugin.define(view => {
    const key = event => { lastKeys.set(view, event.key); };
    const forget = () => { lastKeys.delete(view); };
    const dom = view.contentDOM;
    dom.addEventListener('keydown', key, true);
    dom.addEventListener('pointerdown', forget, true);
    dom.addEventListener('compositionend', forget, true);
    return {destroy() {
      dom.removeEventListener('keydown', key, true);
      dom.removeEventListener('pointerdown', forget, true);
      dom.removeEventListener('compositionend', forget, true);
    }};
  }),
  EditorView.domEventHandlers({compositionstart(event, view) {
    const dead = lastKeys.get(view) === 'Dead';
    lastKeys.delete(view);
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
  }}),
];

// The Vim package's own paste listener inserts after the caret and leaves Insert mode on, also over
// a Visual selection. There the paste replaces the selected text (the whole lines in line-wise
// Visual mode) and leaves Visual mode; a cut is `d` and leaves Visual mode too. Normal and Insert mode, and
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
  // The cut is `d`: the package deletes the selection (whole lines with their line break in
  // line-wise Visual mode), leaves Visual mode and puts the caret where `d` does, all before this
  // handler returns. The clipboard gets the selected text (the lines' text, with no line break
  // after the last one), which is what the browser's own cut writes.
  const cut = event => {
    const v = inVisual();
    if (!v || view.state.readOnly || !event.clipboardData || view.state.selection.main.empty) return;
    let {from, to} = view.state.selection.main;
    if (v.state.visualLine) {
      const {anchor, head} = v.cm.listSelections()[0];
      from = view.state.doc.line(Math.min(anchor.line, head.line) + 1).from;
      to = view.state.doc.line(Math.max(anchor.line, head.line) + 1).to;
    }
    event.stopImmediatePropagation();
    event.preventDefault();
    event.clipboardData.setData('text/plain', view.state.sliceDoc(from, to));
    Vim.handleKey(v.cm, 'd', 'user');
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
const readingText = new WeakSet();
const readsText = Prec.highest(EditorView.inputHandler.of((view, from, to, text) => {
  if (outsideInsert(view) && text.length === 1) {
    readingText.add(view);
    queueMicrotask(() => readingText.delete(view));
  }
  return false;
}));
const keepPrompt = ViewPlugin.define(view => {
  const focus = view.focus;
  const inPrompt = target => target && target !== view.contentDOM && target.tagName === 'INPUT' && view.dom.contains(target);
  view.focus = () => {
    if (readingText.has(view) && inPrompt(view.root.activeElement)) return;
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

// The keymaps share one key handler, which stands where the first of them does: this one keeps it
// ahead of the package's own handler, as the editor's save keymap does with vim off, so that in
// Insert mode the editor's keys still run before the package's.
const saveKeys = Prec.highest(keymap.of(['Ctrl-s', 'Meta-s'].map(key => ({key, run: view => { handlers.get(view)?.onSave(); return true; }}))));

export function vimExtension() { return [vimFirst, saveKeys, softEnter, readsText, visualClipboard, ...composeInInsert, keepPrompt, vim({status: true})]; }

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
