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
    ColumnLabel,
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
    /// Change the sort order (Items; the closed half of Board has its own key).
    Sort,
    /// Filter by labels (Items).
    FilterTag,
    /// Previous state of the Items filter.
    StatePrev,
    /// Next state of the Items filter.
    StateNext,
    /// Next kind of the Items filter: any, note, todo.
    Kind,
    /// Clear every filter of Items.
    ClearFilter,
    /// Edit the tags of the open item.
    EditTags,
    /// Archive the selected resource (Item).
    Archive,
    /// Attach a file to the open item (Item, Resources).
    AttachFile,
    /// Open the selected file resource with the system's viewer (Item).
    OpenFile,
    /// Add a repository to the open item (Item, Resources).
    AddRepository,
    /// Copy the path of the selected repository's clone (Item, Resources).
    CopyPath,
    /// Fetch and pin the tip of the selected repository (Item, Resources); asks first.
    UpdateRepository,
    /// Stop the git job that runs; offered only while one does.
    StopGit,
    /// Restore the selected parked conflict (Sync).
    Restore,
    /// Show the Items view.
    ViewItems,
    /// Show the Items view with the Todos preset.
    ViewTodos,
    /// Show the Items view with the filter line focused.
    ViewFilter,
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
    ViewId::Items,
    ViewId::Board,
    ViewId::Workflows,
    ViewId::Item,
    ViewId::Sync,
];
const LIST: &[ViewId] = &[ViewId::Items];
const ITEM: &[ViewId] = &[ViewId::Item];
const SYNC: &[ViewId] = &[ViewId::Sync];
const BOARD: &[ViewId] = &[ViewId::Board];
const STAGES: &[ViewId] = &[ViewId::Item, ViewId::Workflows];
const ITEMS: &[ViewId] = &[ViewId::Items, ViewId::Board, ViewId::Item];
const LIST_ITEM: &[ViewId] = &[ViewId::Items, ViewId::Item];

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
    bind(
        "g Home",
        Action::First,
        Scope::Views(&[
            ViewId::Items,
            ViewId::Board,
            ViewId::Workflows,
            ViewId::Sync,
        ]),
        "first row",
    ),
    bind("Home", Action::First, Scope::Views(ITEM), "first row"),
    bind("G End", Action::Last, Scope::Views(LISTS), "last row"),
    bind(
        "h Left",
        Action::Collapse,
        Scope::Views(LIST),
        "collapse, or go to the parent",
    ),
    bind("l Right", Action::Expand, Scope::Views(LIST), "expand"),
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
        Scope::Views(&[ViewId::Items, ViewId::Sync, ViewId::Help]),
        "previous page",
    ),
    bind(
        "PgDn",
        Action::PageDown,
        Scope::Views(&[ViewId::Items, ViewId::Sync, ViewId::Help]),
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
        Scope::Views(LIST),
        "add a note after this one",
    ),
    bind(
        "a",
        Action::AddStage,
        Scope::Views(&[ViewId::Workflows]),
        "add a stage",
    ),
    bind(
        "a",
        Action::AddStage,
        Scope::Views(ITEM),
        "add a stage, or a link in Resources",
    ),
    bind(
        "A",
        Action::AddChild,
        Scope::Views(LIST_ITEM),
        "add a note below this one",
    ),
    bind(
        "t",
        Action::AddTodo,
        Scope::Views(LIST_ITEM),
        "add a todo (asks for a workflow)",
    ),
    bind(
        "T",
        Action::AddChildTodo,
        Scope::Views(LIST_ITEM),
        "add a todo below this one",
    ),
    bind(
        "c",
        Action::CancelReopen,
        Scope::Views(ITEMS),
        "cancel or reopen the todo, or clone a repo",
    ),
    bind(
        "n",
        Action::EditNeeds,
        Scope::Views(STAGES),
        "choose stage needs",
    ),
    bind(
        "g",
        Action::AddRepository,
        Scope::Views(ITEM),
        "first row; on Resources, add a repository",
    ),
    bind(
        "p",
        Action::CopyPath,
        Scope::Views(ITEM),
        "copy the path of a repository's clone",
    ),
    bind(
        "u",
        Action::UpdateRepository,
        Scope::Views(ITEM),
        "update a repository (asks first), else sync",
    ),
    bind(
        "e",
        Action::Edit,
        Scope::Views(&[ViewId::Workflows]),
        "edit the stage description",
    ),
    bind(
        "Space",
        Action::Tick,
        Scope::Views(&[ViewId::Workflows]),
        "tick or untick a prerequisite in Options",
    ),
    bind(
        "h Left",
        Action::Collapse,
        Scope::Views(&[ViewId::Workflows]),
        "Graph: go to the previous layer",
    ),
    bind(
        "l Right",
        Action::Expand,
        Scope::Views(&[ViewId::Workflows]),
        "Graph: go to the next layer",
    ),
    bind(
        "h Left",
        Action::Collapse,
        Scope::Views(ITEM),
        "Stages graph: go to the previous layer",
    ),
    bind(
        "l Right",
        Action::Expand,
        Scope::Views(ITEM),
        "Stages graph: go to the next layer",
    ),
    bind("r", Action::Rename, Scope::Views(LIST), "rename"),
    bind(
        "r",
        Action::Rename,
        Scope::Views(&[ViewId::Workflows]),
        "rename the selected stage",
    ),
    bind(
        "r",
        Action::Rename,
        Scope::Views(ITEM),
        "rename the selected stage, or edit a resource",
    ),
    bind(
        "f",
        Action::AttachFile,
        Scope::Views(ITEM),
        "attach a file (asks for its path)",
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
        Scope::Views(&[ViewId::Items, ViewId::Board]),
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
        Scope::Views(LIST),
        "choose a stage status",
    ),
    bind(
        "s",
        Action::SetStatus,
        Scope::Views(ITEM),
        "stage status, save a file, or repo state",
    ),
    bind(
        "m",
        Action::Move,
        Scope::Views(LIST),
        "move to a new parent",
    ),
    bind(
        "J",
        Action::ReorderDown,
        Scope::Views(LIST),
        "move down among siblings",
    ),
    bind(
        "K",
        Action::ReorderUp,
        Scope::Views(LIST),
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
        Scope::Views(LIST),
        "delete (asks first)",
    ),
    bind(
        "d",
        Action::Delete,
        Scope::Views(&[ViewId::Workflows]),
        "delete the selected stage (asks first)",
    ),
    bind(
        "d",
        Action::Delete,
        Scope::Views(ITEM),
        "delete the selected stage or resource (asks first)",
    ),
    bind(
        "o",
        Action::OpenLink,
        Scope::Views(LIST_ITEM),
        "open a resource or link",
    ),
    bind(
        "O",
        Action::OpenFile,
        Scope::Views(ITEM),
        "open the selected file in the system viewer",
    ),
    bind(
        "y",
        Action::CopyLink,
        Scope::Views(&[ViewId::Items, ViewId::Board]),
        "copy a noted: link",
    ),
    bind(
        "y",
        Action::CopyLink,
        Scope::Views(ITEM),
        "copy a noted: link, or a repository's clone command",
    ),
    bind(
        "Tab",
        Action::NextTab,
        Scope::Views(&[ViewId::Items, ViewId::Item, ViewId::Workflows]),
        "next panel, tab or section",
    ),
    bind(
        "S-Tab",
        Action::PrevTab,
        Scope::Views(&[ViewId::Items, ViewId::Item, ViewId::Workflows]),
        "previous panel, tab or section",
    ),
    bind(
        "z",
        Action::Sort,
        Scope::Views(LIST),
        "change the sort order",
    ),
    bind(
        "#",
        Action::FilterTag,
        Scope::Views(LIST),
        "filter by label",
    ),
    bind("[", Action::StatePrev, Scope::Views(LIST), "previous state"),
    bind("]", Action::StateNext, Scope::Views(LIST), "next state"),
    bind(
        "f",
        Action::Kind,
        Scope::Views(LIST),
        "kind: any, note, todo",
    ),
    bind(
        "0",
        Action::ClearFilter,
        Scope::Views(LIST),
        "clear every filter",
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
        "f",
        Action::ColumnLabel,
        Scope::Views(BOARD),
        "change which label the column is",
    ),
    bind(
        "r",
        Action::Rename,
        Scope::Views(BOARD),
        "rename the column's label (asks first)",
    ),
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
    bind("1", Action::ViewItems, Scope::Global, "items"),
    bind(
        "2",
        Action::ViewTodos,
        Scope::Global,
        "open todos by due date",
    ),
    bind("3", Action::ViewBoard, Scope::Global, "board"),
    bind("4", Action::ViewWorkflows, Scope::Global, "workflows"),
    bind("/", Action::ViewFilter, Scope::Global, "filter the items"),
    bind("S", Action::ViewSync, Scope::Global, "sync"),
    bind("?", Action::ViewHelp, Scope::Global, "help"),
    bind("F1", Action::ViewHelp, Scope::Views(LIST), "help"),
    bind(": Ctrl-P", Action::Palette, Scope::Global, "commands"),
    bind("q", Action::Quit, Scope::Global, "quit"),
    bind("X", Action::StopGit, Scope::Global, "stop git"),
];

/// The action of a key in a view: the first binding of [`BINDINGS`] whose scope names the
/// view and whose keys include it; global bindings are not looked at.
pub fn action(view: ViewId, key: KeyEvent) -> Option<Action> {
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
        ViewId::Items => crate::views::items::offers,
        ViewId::Item => crate::views::item::offers,
        ViewId::Board => crate::views::board::offers,
        ViewId::Workflows => crate::views::workflows::offers,
        ViewId::Sync => crate::views::sync::offers,
        ViewId::Help => crate::views::help::offers,
        ViewId::Editor => crate::views::editor::offers,
    };
    // In the filter line `Esc` is the line's own key (leave it, keep the filter), as Help says
    // by not listing Back there: the command section lists no "back" that would not go back.
    let typing = crate::views::items::typing(state);
    executable(state)
        .into_iter()
        .filter(|(b, _)| match b.scope {
            Scope::Views(_) => offers(state, b.action),
            Scope::Global => {
                visible_in_help(state, b)
                    && !(typing && b.action == Action::Back)
                    && (b.action != Action::StopGit || state.git.is_some())
            }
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
    match binding.action {
        // In the Item view `u` is the repository update, which syncs on any other row.
        Action::SyncNow => {
            state.shared.sync != crate::app::SyncIndicator::NoRemote
                && state.view != ViewId::Item
        }
        _ => true,
    }
}

pub(crate) fn executable(state: &crate::State) -> Vec<(&'static Binding, &'static str)> {
    let typing = crate::views::items::typing(state);
    bindings_for(state.view)
        .into_iter()
        .filter_map(|binding| {
            let key = keys_of(binding, typing)?.split_whitespace().next()?;
            Some((binding, key))
        })
        .collect()
}

/// The keys of a binding that still act while a text field takes every printable character
/// (`typing`): only the keys with a name. `None` when it has none.
pub(crate) fn keys_of(binding: &Binding, typing: bool) -> Option<&'static str> {
    if typing {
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
    fn lowercase_a_is_scoped_to_items_and_item() {
        let press = KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE);
        let release = KeyEvent {
            kind: KeyEventKind::Release,
            ..press
        };
        for view in ViewId::ALL {
            let expected = match view {
                ViewId::Items => Some(Action::AddSibling),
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
