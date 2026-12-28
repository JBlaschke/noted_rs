//! Repositories on the item page (M12, D48, D53): the two form routes, the card and the pop-overs.
//!
//! The server knows what is stored and nothing else. It runs no `git`, contacts no address and
//! cannot see a clone, and it does not depend on `noted-git`. The address, the branch and the pin
//! are untrusted text: they are drawn as escaped text, never as an `href` or in an attribute that a
//! script reads as a URL, and the two commands of the card come from `noted_core::repository`,
//! which gives none for a stored value that fails its check. No route writes a pin.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Redirect, Response};
use maud::{Html, html};
use noted_core::item::ResourceKind;
use noted_core::ops::{self, NewRepository, OpError, RepositoryPatch};
use noted_core::repository::{AddressKind, HTTP_NOTICE, RepoInput, Repository, check_ref};
use noted_core::{Expect, Hash, Index, Item, ItemId, Problem, Resource, Store};
use serde::Deserialize;

use crate::app::AppState;
use crate::auth::{CsrfForm, SignedIn};
use crate::pages::item::{self, Draft, Issue, ShowQuery, Typed};
use crate::pages::item_edit::field_text;
use crate::pages::layout::{self, PageError};
use crate::render::MarkdownPage;

const STALE_ADD: &str = "The item changed since the page was loaded. Look at the current values and add the repository again.";
const STALE_EDIT: &str =
    "The item changed since the page was loaded. Look at the current values and save again.";

/// The sentence that stands under every card, whatever the card shows.
const CLONES_ARE_ELSEWHERE: &str =
    "Clones are made on a device with noted; this page cannot see them.";

/// The form of both routes. A `git_pin` field, or any other that is not listed, is not read.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct RepositoryForm {
    /// The hash of the item the form was made from.
    #[serde(default)]
    pub hash: Option<String>,
    /// The address, with an optional `#BRANCH`.
    #[serde(default)]
    pub address: String,
    /// The branch or tag, or empty.
    #[serde(default)]
    pub branch: String,
    /// The title, or empty.
    #[serde(default)]
    pub title: String,
    /// The Markdown note, or empty.
    #[serde(default)]
    pub note: String,
    /// Present when the note is written with `\0` for NUL and `\\` for a backslash.
    #[serde(default)]
    pub escaped_text: bool,
}

/// `POST /items/{id}/repositories`: adds a repository (`ops::add_repository`).
pub async fn add_repository(
    State(state): State<AppState>,
    user: SignedIn,
    Path(raw): Path<String>,
    CsrfForm(form): CsrfForm<RepositoryForm>,
) -> Result<Response, PageError> {
    let id = item::id(&raw)?;
    let dashboard = state.dashboard();
    state
        .blocking(move |store, index| {
            Save {
                store,
                index,
                user: &user,
                dashboard,
                id,
                target: None,
                form,
            }
            .run()
        })
        .await
}

/// `POST /items/{id}/repositories/{rid}`: edits a repository (`ops::edit_repository`).
pub async fn edit_repository(
    State(state): State<AppState>,
    user: SignedIn,
    Path((raw, rid)): Path<(String, String)>,
    CsrfForm(form): CsrfForm<RepositoryForm>,
) -> Result<Response, PageError> {
    let id = item::id(&raw)?;
    let dashboard = state.dashboard();
    state
        .blocking(move |store, index| {
            Save {
                store,
                index,
                user: &user,
                dashboard,
                id,
                target: Some(&rid),
                form,
            }
            .run()
        })
        .await
}

/// What the two handlers share: the write, and the page drawn again when it is refused.
struct Save<'a> {
    store: &'a Store,
    index: &'a Index,
    user: &'a SignedIn,
    dashboard: layout::Dashboard,
    id: ItemId,
    /// The repository that an Edit changes; `None` for an Add.
    target: Option<&'a str>,
    form: RepositoryForm,
}

impl Save<'_> {
    /// Finds the target, checks the posted version, then writes; a refusal draws the item page
    /// with the pop-over open. The target comes first, so that a stale post to something that is
    /// not a repository is refused as a fresh one is (404, 400) and not with a page that has no
    /// pop-over to show the typed text in.
    fn run(self) -> Result<Response, PageError> {
        let (item, current) = item::load(self.store, self.id)?;
        let stored = match self.target {
            None => None,
            Some(rid) => match item.resource(rid) {
                None => return Err(PageError::NotFound),
                Some(r) if r.kind() != ResourceKind::Repository => {
                    return Err(PageError::BadRequest("not a repository".into()));
                }
                Some(r) => Some(r),
            },
        };
        let issue = match item::expected(&self.form.hash, current) {
            Err(issue) => issue,
            Ok(expect) => match self.write(expect, stored)? {
                Ok(rid) => {
                    let to = format!("/items/{}#resource-{rid}", self.id);
                    return Ok(Redirect::to(&to).into_response());
                }
                Err(issue) => issue,
            },
        };
        self.refuse(issue)
    }

    fn write(
        &self,
        expect: Hash,
        stored: Option<&Resource>,
    ) -> Result<Result<String, Issue>, PageError> {
        let (address, git_ref) = match self.input(stored) {
            Ok(input) => input,
            Err(issue) => return Ok(Err(issue)),
        };
        let note = match layout::submitted_text(&self.form.note, self.form.escaped_text) {
            Ok(note) => note,
            Err(reason) => return Ok(Err(Issue::invalid(reason))),
        };
        let title = Some(self.form.title.clone());
        let (store, id, actor) = (self.store, &self.id, self.user.actor.as_str());
        let written = match self.target {
            None => {
                let new = NewRepository {
                    input: RepoInput { address, git_ref },
                    title,
                    note: Some(note),
                };
                ops::add_repository(store, id, new, Expect::Hash(expect), actor).map(|(rid, _)| rid)
            }
            Some(rid) => {
                let patch = RepositoryPatch {
                    address: Some(address),
                    git_ref: Some(git_ref),
                    title: Some(title),
                    note: Some(Some(note)),
                };
                ops::edit_repository(store, id, rid, patch, Expect::Hash(expect), actor)
                    .map(|_| rid.to_owned())
            }
        };
        match written {
            Ok(rid) => Ok(Ok(rid)),
            Err(error) => Ok(Err(refusal(error)?)),
        }
    }

    /// The address and the reference, from the `address` (up to the first `#`, as
    /// `RepoInput::parse` splits it) and the `branch`. What the op checks, it checks again.
    /// An address that is the stored one is not split: a stored value that fails its check is
    /// written back byte for byte when only the title or the note is edited.
    fn input(&self, stored: Option<&Resource>) -> Result<(String, Option<String>), Issue> {
        let text = self.form.address.trim();
        let unchanged = stored
            .and_then(|r| r.git.as_deref())
            .is_some_and(|git| git.trim() == text);
        let (address, named) = match text.split_once('#') {
            Some((address, named)) if !unchanged => (address, Some(named)),
            _ => (text, None),
        };
        let branch = self.form.branch.trim();
        let git_ref = match (named, branch) {
            (Some(named), branch) if !branch.is_empty() && named != branch => {
                return Err(Issue::invalid("two branches given"));
            }
            (Some(named), _) => {
                check_ref(named).map_err(|e| Issue::invalid(format!("Branch or tag: {e}")))?;
                Some(named)
            }
            (None, "") => None,
            (None, branch) => Some(branch),
        };
        Ok((address.to_owned(), git_ref.map(str::to_owned)))
    }

    fn refuse(self, issue: Issue) -> Result<Response, PageError> {
        let conflict = issue.0 == StatusCode::CONFLICT;
        let draft = Draft {
            status: issue.0,
            reason: match (conflict, self.target) {
                (false, _) => issue.1,
                (true, None) => STALE_ADD.to_owned(),
                (true, Some(_)) => STALE_EDIT.to_owned(),
            },
            hash: self.form.hash.clone(),
            typed: Typed::Repository {
                resource: self.target.map(str::to_owned),
                form: self.form,
            },
        };
        item::item_response(
            self.store,
            self.index,
            self.user,
            self.dashboard,
            self.id,
            &ShowQuery::default(),
            draft.status,
            Some(&draft),
        )
    }
}

/// What an op's refusal says on the page: the sentence of the check, after the name of its field.
fn refusal(error: OpError) -> Result<Issue, PageError> {
    let OpError::Invalid(problems) = error else {
        return Issue::op(error);
    };
    let say = |p: &Problem| {
        let field = if p.key.ends_with(".git") {
            "Address"
        } else if p.key.ends_with(".git_ref") {
            "Branch or tag"
        } else if p.key.ends_with(".title") {
            "Title"
        } else {
            return p.to_string();
        };
        format!("{field}: {}", p.message)
    };
    let said: Vec<String> = problems.iter().map(say).collect();
    Ok(Issue::invalid(said.join("; ")))
}

/// What the cards and pop-overs of repositories are drawn from.
pub(super) struct View<'a> {
    pub(super) user: &'a SignedIn,
    pub(super) item: &'a Item,
    pub(super) hash: Hash,
    pub(super) markdown: &'a MarkdownPage<'a>,
    pub(super) draft: Option<&'a Draft>,
}

/// The text that names a resource in a heading or a sentence: the title, else the address.
pub(super) fn name(r: &Resource) -> &str {
    r.title
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .or(r.git.as_deref())
        .unwrap_or(&r.url)
}

/// The values a pop-over shows: what was typed when the form was refused, else what is stored.
struct Values {
    address: String,
    branch: String,
    title: String,
    note: String,
    escaped: bool,
}

impl Values {
    fn of(typed: Option<&RepositoryForm>, stored: Option<&Resource>) -> Self {
        if let Some(form) = typed {
            let (note, escaped) = field_text(&form.note, form.escaped_text);
            return Self {
                address: form.address.clone(),
                branch: form.branch.clone(),
                title: form.title.clone(),
                note,
                escaped,
            };
        }
        let Some(r) = stored else {
            return Self {
                address: String::new(),
                branch: String::new(),
                title: String::new(),
                note: String::new(),
                escaped: false,
            };
        };
        let (note, escaped) = field_text(r.note.as_deref().unwrap_or_default(), false);
        Self {
            address: r.git.clone().unwrap_or_default(),
            branch: r.git_ref.clone().unwrap_or_default(),
            title: r.title.clone().unwrap_or_default(),
            note,
            escaped,
        }
    }
}

/// The form of a pop-over: Add and Edit have the same fields.
fn form(
    view: &View<'_>,
    action: &str,
    version: &str,
    typed: Option<&Draft>,
    values: &Values,
    buttons: Vec<Html>,
    edit: bool,
) -> Html {
    html! {
        form method="post" action=(action) data-draft[typed.is_some()] data-unsaved[typed.is_some()] {
            (layout::csrf_field(view.user)) (layout::version_field(version, None))
            @if let Some(d) = typed { (d.alert()) }
            label { "Address"
                input name="address" value=(&values.address) required autocomplete="off" autocapitalize="off" spellcheck="false"
                    placeholder="https://host/owner/repo.git or owner/repo" autofocus[typed.is_some()];
            }
            p.resource-hint { "Do not put a password or a token in the address" }
            p.resource-hint { "an http address is not encrypted: use https if the host has it" }
            label { "Branch or tag" input name="branch" value=(&values.branch) autocomplete="off" autocapitalize="off" spellcheck="false" placeholder="default branch"; }
            label { "Title" input name="title" value=(&values.title); }
            label { "Note" textarea name="note" rows="3" { "\n" (&values.note) } }
            @if values.escaped {
                input type="hidden" name="escaped_text" value="true";
                p.resource-hint { (r"Use \0 for NUL and \\ for a backslash in the note.") }
            }
            @if edit { p.resource-hint { "Changing the address or the branch removes the pin." } }
            (layout::button_row(buttons))
        }
    }
}

/// The "Add repository" pop-over of the Resources section.
pub(super) fn add_pop(view: &View<'_>) -> Html {
    let typed = view.draft.and_then(|d| match &d.typed {
        Typed::Repository {
            resource: None,
            form,
        } => Some((d, form)),
        _ => None,
    });
    let version = typed.map_or_else(|| view.hash.to_string(), |(d, _)| d.version(view.hash));
    let panel = form(
        view,
        &format!("/items/{}/repositories", view.item.id),
        &version,
        typed.map(|(d, _)| d),
        &Values::of(typed.map(|(_, f)| f), None),
        vec![
            html! { button { "Add repository" } },
            item::card_cancel(view.item.id),
        ],
        false,
    );
    layout::pop(html! { "Add repository" }, panel, typed.is_some())
}

fn edit_pop(view: &View<'_>, r: &Resource) -> Html {
    let typed = view.draft.and_then(|d| match &d.typed {
        Typed::Repository {
            resource: Some(resource),
            form,
        } if *resource == r.id => Some((d, form)),
        _ => None,
    });
    let version = typed.map_or_else(|| view.hash.to_string(), |(d, _)| d.version(view.hash));
    let conflict = typed.is_some_and(|(d, _)| d.status == StatusCode::CONFLICT);
    let panel = form(
        view,
        &format!("/items/{}/repositories/{}", view.item.id, r.id),
        &version,
        typed.map(|(d, _)| d),
        &Values::of(typed.map(|(_, f)| f), Some(r)),
        vec![
            html! { button { @if conflict { "Apply to current version" } @else { "Save" } } },
            item::card_cancel(view.item.id),
        ],
        true,
    );
    layout::pop(html! { "Edit" }, panel, typed.is_some())
}

/// The host and the path of a checked address, which name a repository that has no title.
fn host_and_path(repo: &Repository<'_>) -> Option<String> {
    let host = repo.host()?;
    let address = repo.clone_address()?;
    let tail = &address[address.find(host)? + host.len()..];
    let path = match tail.strip_prefix(':') {
        Some(rest) => match rest.split_once('/') {
            Some((port, path))
                if address.contains("://")
                    && !port.is_empty()
                    && port.bytes().all(|b| b.is_ascii_digit()) =>
            {
                path
            }
            _ => rest,
        },
        None => tail.trim_start_matches('/'),
    };
    Some(format!("{host}/{}", path.trim_end_matches('/')))
}

/// A command of the card and its Copy button. The button is drawn `hidden`: a script shows it.
fn command(which: &str, text: &str) -> Html {
    html! {
        div.repo-command {
            code data-clone=(which) { (text) }
            button.secondary.small.repo-copy type="button" data-copy=(which) hidden { "Copy" }
        }
    }
}

/// The card of a repository. `delete` is the card's Delete pop-over, which `item.rs` draws.
///
/// The address is text. The two commands are `Repository::clone_command` and
/// `Repository::git_command`, character for character: for a stored value that fails its check
/// they are `None`, and then the card has no `data-clone` and no `data-copy`.
pub(super) fn card(view: &View<'_>, i: usize, r: &Resource, delete: Html) -> Html {
    let Some(repo) = r.repository() else {
        return html! {};
    };
    let checked = repo.kind();
    let noted = repo.clone_command(&view.item.id, &r.id);
    let git = repo.git_command();
    let title = r.title.as_deref().filter(|s| !s.trim().is_empty());
    let shown = title
        .map(str::to_owned)
        .or_else(|| host_and_path(&repo))
        .unwrap_or_else(|| repo.address.to_owned());
    let short: Option<String> = repo.pin.map(|pin| pin.chars().take(7).collect());
    html! {
        li.card.resource.repository id={"resource-" (&r.id)} data-repo=(&r.id) {
            div.resource-head {
                span.resource-kind { "Repository" }
                div.resource-title {
                    span.resource-name { (shown) }
                    p.resource-meta.repo-address { (repo.address) }
                    @if matches!(checked, Ok(AddressKind::Http)) { p.resource-meta { (HTTP_NOTICE) } }
                    @if let Err(reason) = &checked { p.resource-meta.repo-refused { "this address fails its check: " (reason) } }
                    p.resource-meta {
                        @if let Some(git_ref) = repo.git_ref { "branch " (git_ref) } @else { "default branch" }
                        " · "
                        span data-pin title=[repo.pin] {
                            @if let Some(short) = &short { "pinned " (short) } @else { "not pinned yet" }
                        }
                    }
                }
            }
            @if let Some(note) = &r.note { div.markdown {
                (Html::from_already_escaped(view.markdown.render(note, Some(&format!("resource:{i}")))))
            } }
            @if noted.is_some() || git.is_some() {
                div.repo-clone {
                    @if let Some(noted) = &noted { (command("noted", noted)) }
                    @if let Some(git) = &git {
                        details.repo-git { summary { "Without noted" } (command("git", git)) }
                    }
                }
            }
            p.resource-meta.repo-clones { (CLONES_ARE_ELSEWHERE) }
            div.resource-actions data-resource-actions {
                (edit_pop(view, r))
                (delete)
            }
        }
    }
}
