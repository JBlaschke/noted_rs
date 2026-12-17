//! The keys of §9 as data. The Help view is generated from [`BINDINGS`], so it cannot drift.

use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

use crate::app::ViewId;

/// What a key asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Action {
    ViewBoard,
    ViewWorkflows,
    AddChildTodo,
    CancelReopen,
    EditNeeds,
    PrevColumn,
    NextColumn,
    CardLeft,
    CardRight,
    ColumnLeft,
    ColumnRight,
    AddColumn,
    RemoveColumn,
    LabelColor,
    BoardInit,
    UndoMove,
    ToggleClosed,
    /// Move the selection up.
    Up,
    /// Move the selection down.
    Down,
    /// Collapse the row, or go to its parent.
    Collapse,
    /// Expand the row.
    Expand,
    /// Go to the first row.
    First,
    /// Go to the last row.
    Last,
    /// Scroll by a page.
    PageUp,
    /// Scroll forward by a page.
    PageDown,
    /// Pan a conflict detail to the left.
    PanLeft,
    /// Pan a conflict detail to the right.
    PanRight,
    /// Open the selected item, link or conflict.
    Open,
    /// Return to the view before this one, or close what is open.
    Back,
    /// Add a note as a sibling of the selected item.
    AddSibling,
    /// Add a stage to the current todo.
    AddStage,
    /// Add a note as a child of the selected item.
    AddChild,
    /// Add a todo (asks for a workflow).
    AddTodo,
    /// Rename the selected item or stage.
    Rename,
    /// Open the item in the editor.
    Edit,
    /// Open the full file in the external editor.
    ExternalEdit,
    /// Tick the selected stage or, on a todo row, its next open stage.
    Tick,
    /// Choose a status for the selected stage.
    SetStatus,
    /// Move the item to a new parent.
    Move,
    /// Move the item or stage one place down among its siblings.
    ReorderDown,
    /// Move the item or stage one place up among its siblings.
    ReorderUp,
    /// Delete the selected item, stage or resource (asks first).
    Delete,
    /// Open the selected resource or link.
    OpenLink,
    /// Copy a `noted:` link to the item.
    CopyLink,
    /// Run sync now.
    SyncNow,
    /// Go to the next tab or pane.
    NextTab,
    /// Go to the previous tab or pane.
    PrevTab,
    /// Change the sort order (Todos).
    Sort,
    /// Filter by a tag (Todos).
    FilterTag,
    /// Edit the tags of the open item.
    EditTags,
    /// Archive the selected resource (Item).
    Archive,
    /// Restore the selected parked conflict (Sync).
    Restore,
    /// Show the Tree view.
    ViewTree,
    /// Show the Todos view.
    ViewTodos,
    /// Show the Search view.
    ViewSearch,
    /// Show the Sync view.
    ViewSync,
    /// Show the Help view.
    ViewHelp,
    /// Filter the actions available here.
    Palette,
    /// Quit.
    Quit,
}

/// Where a binding applies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// In every view, after the view itself did not use the key.
    Global,
    /// In the views listed.
    Views(&'static [ViewId]),
}

/// One line of the keymap.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Binding {
    /// The keys as the help shows them, separated by spaces: `j`, `Down`, `Enter`, `Space`,
    /// `Esc`, `Tab`, `S-Tab`. A single character is that character key, case included.
    pub keys: &'static str,
    /// What they ask for.
    pub action: Action,
    /// Where.
    pub scope: Scope,
    /// The help text.
    pub help: &'static str,
}

const LISTS: &[ViewId] = &[
    ViewId::Tree,
    ViewId::Todos,
    ViewId::Board,
    ViewId::Workflows,
    ViewId::Item,
    ViewId::Search,
    ViewId::Sync,
];
const TREE: &[ViewId] = &[ViewId::Tree];
const TODOS: &[ViewId] = &[ViewId::Todos];
const ITEM: &[ViewId] = &[ViewId::Item];
const SYNC: &[ViewId] = &[ViewId::Sync];
const BOARD: &[ViewId] = &[ViewId::Board];
const STAGES: &[ViewId] = &[ViewId::Item, ViewId::Workflows];
const ITEMS: &[ViewId] = &[ViewId::Tree, ViewId::Todos, ViewId::Board, ViewId::Item];
const TREE_ITEM: &[ViewId] = &[ViewId::Tree, ViewId::Item];
const TREE_TODOS: &[ViewId] = &[ViewId::Tree, ViewId::Todos];
const TODOS_ITEM: &[ViewId] = &[ViewId::Todos, ViewId::Item];

const fn bind(keys: &'static str, action: Action, scope: Scope, help: &'static str) -> Binding {
    Binding {
        keys,
        action,
        scope,
        help,
    }
}

/// The keymap of §9. In the Search view the text field takes every character key, so only
/// the bindings on named keys apply there.
pub const BINDINGS: &[Binding] = &[
    bind("j Down", Action::Down, Scope::Views(LISTS), "move down"),
    bind("k Up", Action::Up, Scope::Views(LISTS), "move up"),
    bind("g Home", Action::First, Scope::Views(LISTS), "first row"),
    bind("G End", Action::Last, Scope::Views(LISTS), "last row"),
    bind(
        "h Left",
        Action::Collapse,
        Scope::Views(TREE),
        "collapse, or go to the parent",
    ),
    bind("l Right", Action::Expand, Scope::Views(TREE), "expand"),
    bind("Up", Action::Up, Scope::Views(&[ViewId::Help]), "scroll up"),
    bind(
        "Down",
        Action::Down,
        Scope::Views(&[ViewId::Help]),
        "scroll down",
    ),
    bind(
        "Home",
        Action::First,
        Scope::Views(&[ViewId::Help]),
        "first line",
    ),
    bind(
        "End",
        Action::Last,
        Scope::Views(&[ViewId::Help]),
        "last line",
    ),
    bind(
        "PgUp",
        Action::PageUp,
        Scope::Views(&[ViewId::Sync, ViewId::Help]),
        "previous page",
    ),
    bind(
        "PgDn",
        Action::PageDown,
        Scope::Views(&[ViewId::Sync, ViewId::Help]),
        "next page",
    ),
    bind(
        "Left",
        Action::PanLeft,
        Scope::Views(SYNC),
        "scroll detail left",
    ),
    bind(
        "Right",
        Action::PanRight,
        Scope::Views(SYNC),
        "scroll detail right",
    ),
    bind("Enter", Action::Open, Scope::Views(LISTS), "open"),
    bind("Esc", Action::Back, Scope::Global, "back"),
    bind(
        "a",
        Action::AddSibling,
        Scope::Views(TREE),
        "add a note after this one",
    ),
    bind("a", Action::AddStage, Scope::Views(STAGES), "add a stage"),
    bind(
        "A",
        Action::AddChild,
        Scope::Views(TREE_ITEM),
        "add a note below this one",
    ),
    bind(
        "t",
        Action::AddTodo,
        Scope::Views(TREE_ITEM),
        "add a todo (asks for a workflow)",
    ),
    bind(
        "T",
        Action::AddChildTodo,
        Scope::Views(TREE_ITEM),
        "add a todo below this one",
    ),
    bind(
        "c",
        Action::CancelReopen,
        Scope::Views(ITEMS),
        "cancel or reopen the todo",
    ),
    bind(
        "n",
        Action::EditNeeds,
        Scope::Views(STAGES),
        "choose stage needs",
    ),
    bind(
        "e",
        Action::Edit,
        Scope::Views(&[ViewId::Workflows]),
        "edit the stage description",
    ),
    bind("r", Action::Rename, Scope::Views(TREE_TODOS), "rename"),
    bind(
        "r",
        Action::Rename,
        Scope::Views(STAGES),
        "rename the selected stage",
    ),
    bind("e", Action::Edit, Scope::Views(ITEMS), "edit body"),
    bind(
        "E",
        Action::ExternalEdit,
        Scope::Views(ITEMS),
        "edit in $EDITOR",
    ),
    bind(
        "Space",
        Action::Tick,
        Scope::Views(&[ViewId::Tree, ViewId::Todos, ViewId::Board]),
        "tick the stage, or the next open stage",
    ),
    bind(
        "Space",
        Action::Tick,
        Scope::Views(ITEM),
        "mark the selected stage done",
    ),
    bind(
        "s",
        Action::SetStatus,
        Scope::Views(TODOS_ITEM),
        "choose a stage status",
    ),
    bind(
        "m",
        Action::Move,
        Scope::Views(TREE),
        "move to a new parent",
    ),
    bind(
        "J",
        Action::ReorderDown,
        Scope::Views(TREE),
        "move down among siblings",
    ),
    bind(
        "K",
        Action::ReorderUp,
        Scope::Views(TREE),
        "move up among siblings",
    ),
    bind(
        "J",
        Action::ReorderDown,
        Scope::Views(STAGES),
        "move the selected stage down",
    ),
    bind(
        "K",
        Action::ReorderUp,
        Scope::Views(STAGES),
        "move the selected stage up",
    ),
    bind(
        "d",
        Action::Delete,
        Scope::Views(TREE_TODOS),
        "delete (asks first)",
    ),
    bind(
        "d",
        Action::Delete,
        Scope::Views(STAGES),
        "delete the selected stage (asks first)",
    ),
    bind(
        "o",
        Action::OpenLink,
        Scope::Views(TREE_ITEM),
        "open a resource or link",
    ),
    bind(
        "y",
        Action::CopyLink,
        Scope::Views(ITEMS),
        "copy a noted: link",
    ),
    bind(
        "Tab",
        Action::NextTab,
        Scope::Views(&[ViewId::Todos, ViewId::Item, ViewId::Workflows]),
        "next tab or section",
    ),
    bind(
        "S-Tab",
        Action::PrevTab,
        Scope::Views(&[ViewId::Todos, ViewId::Item, ViewId::Workflows]),
        "previous tab or section",
    ),
    bind(
        "z",
        Action::Sort,
        Scope::Views(TODOS),
        "change the sort order",
    ),
    bind(
        "#",
        Action::FilterTag,
        Scope::Views(TODOS),
        "filter by label",
    ),
    bind(
        "#",
        Action::EditTags,
        Scope::Views(&[ViewId::Item, ViewId::Board]),
        "edit labels",
    ),
    bind(
        "x",
        Action::Archive,
        Scope::Views(ITEM),
        "archive the selected link",
    ),
    bind(
        "R",
        Action::Restore,
        Scope::Views(SYNC),
        "restore the parked version",
    ),
    bind(
        "d",
        Action::Delete,
        Scope::Views(SYNC),
        "drop the parked version (asks first)",
    ),
    bind(
        "h Left",
        Action::PrevColumn,
        Scope::Views(BOARD),
        "previous column",
    ),
    bind(
        "l Right",
        Action::NextColumn,
        Scope::Views(BOARD),
        "next column",
    ),
    bind(
        "m",
        Action::Move,
        Scope::Views(BOARD),
        "move the card to a column",
    ),
    bind(
        "J",
        Action::ReorderDown,
        Scope::Views(BOARD),
        "move the card down",
    ),
    bind(
        "K",
        Action::ReorderUp,
        Scope::Views(BOARD),
        "move the card up",
    ),
    bind(
        "H",
        Action::CardLeft,
        Scope::Views(BOARD),
        "move the card left",
    ),
    bind(
        "L",
        Action::CardRight,
        Scope::Views(BOARD),
        "move the card right",
    ),
    bind(
        "<",
        Action::ColumnLeft,
        Scope::Views(BOARD),
        "move the column left",
    ),
    bind(
        ">",
        Action::ColumnRight,
        Scope::Views(BOARD),
        "move the column right",
    ),
    bind("N", Action::AddColumn, Scope::Views(BOARD), "add a column"),
    bind(
        "D",
        Action::RemoveColumn,
        Scope::Views(BOARD),
        "remove the column",
    ),
    bind(
        "C",
        Action::LabelColor,
        Scope::Views(BOARD),
        "change the column label colour",
    ),
    bind(
        "I",
        Action::BoardInit,
        Scope::Views(BOARD),
        "set up the board",
    ),
    bind(
        "U",
        Action::UndoMove,
        Scope::Views(BOARD),
        "undo the last move",
    ),
    bind(
        "z",
        Action::ToggleClosed,
        Scope::Views(BOARD),
        "show or hide closed cards",
    ),
    bind("u", Action::SyncNow, Scope::Global, "sync now"),
    bind("1", Action::ViewTree, Scope::Global, "tree"),
    bind("2", Action::ViewTodos, Scope::Global, "todos"),
    bind("3", Action::ViewBoard, Scope::Global, "board"),
    bind("4", Action::ViewWorkflows, Scope::Global, "workflows"),
    bind("/", Action::ViewSearch, Scope::Global, "search"),
    bind("S", Action::ViewSync, Scope::Global, "sync"),
    bind("?", Action::ViewHelp, Scope::Global, "help"),
    bind(
        "F1",
        Action::ViewHelp,
        Scope::Views(&[ViewId::Search]),
        "help",
    ),
    bind(": Ctrl-P", Action::Palette, Scope::Global, "commands"),
    bind("q", Action::Quit, Scope::Global, "quit"),
];

/// The action of a key in a view: the first binding of [`BINDINGS`] whose scope names the
/// view and whose keys include it; global bindings are not looked at.
pub fn action(view: ViewId, key: KeyEvent) -> Option<Action> {
    if view == ViewId::Search && matches!(key.code, KeyCode::Char(_)) {
        return None;
    }
    lookup(
        key,
        |scope| matches!(scope, Scope::Views(views) if views.contains(&view)),
    )
}

/// The action of a key in the global bindings.
pub fn global_action(key: KeyEvent) -> Option<Action> {
    lookup(key, |scope| scope == Scope::Global)
}

fn lookup(key: KeyEvent, applies: impl Fn(Scope) -> bool) -> Option<Action> {
    if key.kind == KeyEventKind::Release {
        return None;
    }
    let mut buf = [0; 4];
    let name = match key.code {
        KeyCode::Char('p') if key.modifiers == KeyModifiers::CONTROL => "Ctrl-P",
        _ if !(key.modifiers - KeyModifiers::SHIFT).is_empty() => return None,
        KeyCode::Char(' ') => "Space",
        KeyCode::Char(c) => c.encode_utf8(&mut buf),
        KeyCode::Down => "Down",
        KeyCode::Up => "Up",
        KeyCode::PageUp => "PgUp",
        KeyCode::PageDown => "PgDn",
        KeyCode::Left => "Left",
        KeyCode::Right => "Right",
        KeyCode::Home => "Home",
        KeyCode::End => "End",
        KeyCode::Enter => "Enter",
        KeyCode::Esc => "Esc",
        KeyCode::F(1) => "F1",
        KeyCode::Tab if key.modifiers.is_empty() => "Tab",
        KeyCode::Tab | KeyCode::BackTab => "S-Tab",
        _ => return None,
    };
    BINDINGS
        .iter()
        .find(|b| applies(b.scope) && b.keys.split_whitespace().any(|k| k == name))
        .map(|b| b.action)
}

/// The bindings that apply in a view, its own first, then the global ones; what Help lists.
pub fn bindings_for(view: ViewId) -> Vec<&'static Binding> {
    if view == ViewId::Editor {
        return vec![];
    }
    BINDINGS
        .iter()
        .filter(|b| matches!(b.scope, Scope::Views(views) if views.contains(&view)))
        .chain(BINDINGS.iter().filter(|b| b.scope == Scope::Global))
        .collect()
}

/// Bindings with an executable key after the current text field takes its input.
pub fn available(state: &crate::State) -> Vec<(&'static Binding, &'static str)> {
    let offers = match state.view {
        ViewId::Tree => crate::views::tree::offers,
        ViewId::Item => crate::views::item::offers,
        ViewId::Todos => crate::views::todos::offers,
        ViewId::Board => crate::views::board::offers,
        ViewId::Workflows => crate::views::workflows::offers,
        ViewId::Search => crate::views::search::offers,
        ViewId::Sync => crate::views::sync::offers,
        ViewId::Help => crate::views::help::offers,
        ViewId::Editor => crate::views::editor::offers,
    };
    executable(state)
        .into_iter()
        .filter(|(b, _)| match b.scope {
            Scope::Views(_) => offers(state, b.action),
            Scope::Global => visible_in_help(state, b),
        })
        .collect()
}

pub(crate) fn visible_in_help(state: &crate::State, binding: &Binding) -> bool {
    let sync_view = state.view == ViewId::Sync
        || (state.view == ViewId::Help
            && state.back.last().is_some_and(|d| d.view == ViewId::Sync));
    if sync_view
        && matches!(
            binding.action,
            Action::Open | Action::Restore | Action::Delete
        )
    {
        return state.sync.can_act_on_selection();
    }
    !(binding.action == Action::SyncNow && state.shared.sync == crate::app::SyncIndicator::NoRemote)
}

pub(crate) fn executable(state: &crate::State) -> Vec<(&'static Binding, &'static str)> {
    bindings_for(state.view)
        .into_iter()
        .filter_map(|binding| {
            let key = usable_keys(state.view, binding)?
                .split_whitespace()
                .next()?;
            Some((binding, key))
        })
        .collect()
}

/// The key column after the Search input takes all printable characters.
pub(crate) fn usable_keys(view: ViewId, binding: &Binding) -> Option<&'static str> {
    if view == ViewId::Search {
        binding
            .keys
            .split_whitespace()
            .find(|key| key.len() > 1 && *key != "Space")
    } else {
        Some(binding.keys)
    }
}

/// Convert a keymap spelling to the press used when executing a palette choice.
pub fn press(key: &str) -> Option<KeyEvent> {
    let code = match key {
        "Ctrl-P" => return Some(KeyEvent::new(KeyCode::Char('p'), KeyModifiers::CONTROL)),
        "Space" => KeyCode::Char(' '),
        "Enter" => KeyCode::Enter,
        "Esc" => KeyCode::Esc,
        "Up" => KeyCode::Up,
        "PgUp" | "PageUp" => KeyCode::PageUp,
        "PgDn" | "PageDown" => KeyCode::PageDown,
        "Down" => KeyCode::Down,
        "Home" => KeyCode::Home,
        "End" => KeyCode::End,
        "Left" => KeyCode::Left,
        "Right" => KeyCode::Right,
        "Tab" => KeyCode::Tab,
        "S-Tab" => KeyCode::BackTab,
        "F1" => KeyCode::F(1),
        k if k.chars().count() == 1 => KeyCode::Char(k.chars().next()?),
        _ => return None,
    };
    Some(KeyEvent::new(code, KeyModifiers::NONE))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lowercase_a_is_scoped_to_tree_and_item() {
        let press = KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE);
        let release = KeyEvent {
            kind: KeyEventKind::Release,
            ..press
        };
        for view in ViewId::ALL {
            let expected = match view {
                ViewId::Tree => Some(Action::AddSibling),
                ViewId::Item | ViewId::Workflows => Some(Action::AddStage),
                _ => None,
            };
            assert_eq!(action(view, press), expected);
            assert_eq!(action(view, release), None);
            let mut listed = bindings_for(view).into_iter().filter(|b| b.keys == "a");
            assert_eq!(listed.next().map(|b| b.action), expected);
            assert!(listed.next().is_none());
        }
    }

    #[test]
    fn no_view_binds_a_key_twice() {
        for view in ViewId::ALL {
            let mut seen = Vec::new();
            for binding in BINDINGS {
                let Scope::Views(views) = binding.scope else {
                    continue;
                };
                if !views.contains(&view) {
                    continue;
                }
                for key in binding.keys.split(' ') {
                    assert!(!seen.contains(&key), "{view:?} binds {key} twice");
                    seen.push(key);
                }
            }
        }
    }
}
