// The editor that enhances the item form's body textarea. Exposed as `NotedEditor` (see build.mjs).
import {EditorState, Compartment, Prec} from '@codemirror/state';
import {EditorView, keymap, drawSelection, highlightActiveLine, dropCursor} from '@codemirror/view';
import {history, defaultKeymap, historyKeymap, deleteCharBackward, insertNewlineAndIndent} from '@codemirror/commands';
import {searchKeymap, highlightSelectionMatches} from '@codemirror/search';
import {syntaxHighlighting, HighlightStyle} from '@codemirror/language';
import {tags as t} from '@lezer/highlight';
import {editorMarkdown} from './langs.js';
import {handlers, startInsert, vimExtension, vimKeys, outsideInsert} from './vim.js';

// Colours come from custom properties that the page stylesheet defines for light and dark.
const highlight = HighlightStyle.define([
  {tag: t.heading, color: 'var(--tok-heading)', fontWeight: '700'},
  {tag: t.strong, fontWeight: '700'},
  {tag: t.emphasis, fontStyle: 'italic'},
  {tag: t.strikethrough, textDecoration: 'line-through'},
  {tag: [t.link, t.url], color: 'var(--tok-link)', textDecoration: 'underline'},
  {tag: t.quote, color: 'var(--tok-comment)', fontStyle: 'italic'},
  {tag: t.monospace, color: 'var(--tok-string)'},
  {tag: [t.processingInstruction, t.contentSeparator, t.meta], color: 'var(--tok-mark)'},
  {tag: [t.keyword, t.operatorKeyword, t.modifier, t.controlKeyword, t.definitionKeyword, t.moduleKeyword], color: 'var(--tok-keyword)'},
  {tag: [t.string, t.special(t.string), t.regexp, t.character], color: 'var(--tok-string)'},
  {tag: [t.number, t.bool, t.null, t.atom, t.literal], color: 'var(--tok-number)'},
  {tag: [t.comment, t.lineComment, t.blockComment, t.docComment], color: 'var(--tok-comment)', fontStyle: 'italic'},
  {tag: [t.function(t.variableName), t.function(t.propertyName), t.labelName, t.macroName], color: 'var(--tok-function)'},
  {tag: [t.typeName, t.className, t.namespace, t.tagName], color: 'var(--tok-type)'},
  {tag: [t.propertyName, t.attributeName, t.definition(t.variableName)], color: 'var(--tok-property)'},
  {tag: [t.operator, t.punctuation, t.bracket], color: 'var(--tok-mark)'},
  {tag: t.inserted, color: 'var(--ok)'},
  {tag: t.deleted, color: 'var(--bad)'},
  {tag: t.invalid, color: 'var(--bad)'},
]);

const fieldSize = new CSSStyleSheet();
fieldSize.replaceSync(':host { font-size: 14px } @media (pointer: coarse) { :host { font-size: 16px } }');

const theme = EditorView.theme({
  '&': {color: 'var(--fg)', backgroundColor: 'var(--card)', border: '1px solid var(--line)', borderRadius: '6px',
    fontSize: 'inherit', maxHeight: '70vh'},
  '&.cm-focused': {outline: '2px solid var(--accent)', outlineOffset: '-2px'},
  '.cm-scroller': {fontFamily: 'ui-monospace, monospace', lineHeight: '1.5', overflow: 'auto'},
  '.cm-content': {padding: '.35rem 0', caretColor: 'var(--fg)'},
  '.cm-line': {padding: '0 .6rem'},
  '.cm-cursor, .cm-dropCursor': {borderLeftColor: 'var(--fg)'},
  '.cm-fat-cursor': {background: 'color-mix(in srgb, var(--accent) 60%, transparent) !important', outline: 'none !important'},
  '&:not(.cm-focused) .cm-fat-cursor': {background: 'none !important', outline: '1px solid var(--accent) !important'},
  '.cm-selectionBackground': {background: 'color-mix(in srgb, var(--accent) 25%, transparent) !important'},
  '&.cm-focused > .cm-scroller > .cm-selectionLayer .cm-selectionBackground': {background: 'color-mix(in srgb, var(--accent) 30%, transparent) !important'},
  '.cm-activeLine': {backgroundColor: 'color-mix(in srgb, var(--accent) 6%, transparent)'},
  '.cm-selectionMatch': {backgroundColor: 'color-mix(in srgb, var(--warn) 25%, transparent)'},
  '.cm-panels': {backgroundColor: 'var(--card)', color: 'var(--fg)', borderTop: '1px solid var(--line)'},
  '.cm-panels input, .cm-panels button': {font: 'inherit', fontSize: '.88rem', color: 'var(--fg)', background: 'var(--card)',
    border: '1px solid var(--line)', borderRadius: '4px', padding: '.15rem .4rem'},
  '.cm-vim-panel': {padding: '.2rem .6rem', fontFamily: 'ui-monospace, monospace', display: 'flex', alignItems: 'center'},
  '.cm-vim-panel input': {flex: '1', border: '0', outline: '0', background: 'transparent', fontFamily: 'inherit'},
  '.cm-specialChar': {color: 'var(--bad)'},
});

// Chrome joins the lines of a selection that spans lines by itself and writes a style attribute on
// the joined line, which the page's policy (`default-src 'self'`) refuses and reports. Such an edit
// is cancelled and made as the change that CodeMirror would have read back from the DOM: the text
// goes first to the input handlers (Vim reads its commands from a soft keyboard there) and replaces
// the selection only when none takes it. It changes who writes the DOM, never what the input means.
const ownEdit = EditorView.domEventHandlers({
  beforeinput(event, view) {
    const {state} = view, type = event.inputType;
    if (!event.cancelable || event.isComposing || view.composing) return false;
    const {doc} = state;
    if (!state.selection.ranges.some(r => doc.lineAt(r.from).number !== doc.lineAt(r.to).number)) return false;
    let text, userEvent;
    if (type === 'insertText' || type === 'insertFromPaste' || type === 'insertFromYank') {
      text = event.data || event.dataTransfer?.getData('text/plain') || event.data;
      if (text == null) return false;
      userEvent = type === 'insertFromPaste' ? 'input.paste' : 'input.type';
    } else if (type === 'insertLineBreak' || type === 'insertParagraph') {
      text = '\n';
      userEvent = 'input.type';
    } else if (type.startsWith('delete') && type !== 'deleteByDrag') {
      text = '';
      userEvent = 'delete.selection';
    } else return false;
    if (state.readOnly) return true;
    const {from, to} = state.selection.main;
    const change = () => state.update(state.replaceSelection(text), {scrollIntoView: true, userEvent});
    if (state.facet(EditorView.inputHandler).some(handle => handle(view, from, to, text, change))) return true;
    if (type === 'insertLineBreak' || type === 'insertParagraph') insertNewlineAndIndent(view);
    else view.dispatch(change());
    return true;
  },
});

// macOS Ctrl-W ("delete to mark") removes a selection by itself and sends no beforeinput that could
// be cancelled, so a selection over several lines would reach the page's policy as above. The
// editor makes the same change itself. Like Ctrl-K of CodeMirror's macOS keymap it does not use the
// system's kill ring. Vim outside Insert mode has no such key, so there it does nothing.
const killSelection = view => outsideInsert(view) || (!view.state.selection.main.empty && deleteCharBackward(view));

// The height of the textarea's own box (its rows plus padding and border), so that replacing it by
// the editor does not move what lies below.
function rowsHeight(textarea) {
  const style = getComputedStyle(textarea);
  const edges = ['paddingTop', 'paddingBottom', 'borderTopWidth', 'borderBottomWidth']
    .reduce((sum, name) => sum + (parseFloat(style[name]) || 0), 0);
  return `calc(${textarea.rows * 1.5}em + ${edges}px)`;
}

/** Enhance one textarea. Its form stays the source of truth for submission and drafts. */
export function mount(textarea, {vim, insert = false, onSave, onQuit}) {
  const host = document.createElement('div');
  const root = host.attachShadow({mode: 'open'});
  root.adoptedStyleSheets = [fieldSize];
  const vimSlot = new Compartment();
  const save = () => { onSave(); return true; };
  const state = EditorState.create({
    doc: textarea.value,
    selection: {anchor: textarea.selectionStart, head: textarea.selectionEnd},
    extensions: [
      Prec.highest(keymap.of([{key: 'Ctrl-s', run: save}, {key: 'Meta-s', run: save}, ...vimKeys])),
      vimSlot.of(vim ? vimExtension() : []),
      ownEdit, history(), drawSelection(), dropCursor(), highlightActiveLine(), highlightSelectionMatches(),
      keymap.of([{mac: 'Ctrl-w', run: killSelection}, ...defaultKeymap, ...historyKeymap, ...searchKeymap]),
      editorMarkdown,
      syntaxHighlighting(highlight), EditorView.lineWrapping, theme,
      EditorView.theme({'&': {minHeight: `min(70vh, ${rowsHeight(textarea)})`}}),
      EditorView.contentAttributes.of({
        'aria-label': textarea.labels?.[0]?.textContent.trim() || textarea.name,
        spellcheck: 'true', autocapitalize: 'sentences', autocorrect: 'on',
      }),
      EditorView.updateListener.of(update => {
        if (!update.docChanged) return;
        textarea.value = update.state.doc.toString();
        textarea.dispatchEvent(new Event('input', {bubbles: true}));
      }),
    ],
  });
  textarea.after(host);
  let view;
  try {
    view = new EditorView({state, parent: root, root});
  } catch (error) {
    host.remove();
    throw error;
  }
  textarea.hidden = true;
  handlers.set(view, {onSave, onQuit});
  if (vim && insert) startInsert(view);
  view.dom.addEventListener('keydown', event => {
    if (vim && event.key === 'Escape') { event.stopPropagation(); event.preventDefault(); }
  });
  return {
    setVim(on) {
      vim = on;
      view.dispatch({effects: vimSlot.reconfigure(on ? vimExtension() : [])});
    },
    focus() { view.focus(); },
    destroy() {
      const {from, to} = view.state.selection.main;
      handlers.delete(view);
      view.destroy();
      host.remove();
      textarea.hidden = false;
      textarea.setSelectionRange(from, to);
      textarea.focus();
    },
  };
}
