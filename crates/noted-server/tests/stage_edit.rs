//! The stage page of a todo (§10.2 "The stage page", D47, WP-156): one form, one write through
//! `ops::replace_stages`, the item's `hash` as drawn and one `was` per stage that was drawn.
#[allow(dead_code)] // each test binary uses a part of the shared browser
#[path = "dashboard_forms/by_fixture.rs"]
mod by_fixture;
use axum::{http::header, response::Response};
use by_fixture::{Browser, document};
use dom_query::Document;
use noted_core::{
    DocPath, Expect, Hash, Index, ItemId, Kind, Stage, StageStatus, TodoState,
    ops::{self, NewItem, Placement, StageDraft, StagesEdit},
};

/// `store-v12`: Lovelace (done with a note, in progress with a note, not started).
const T1: &str = "01M8RQKSEG0000000000000002";
/// Hopper: three stages not started, two with a note.
const T2: &str = "01M8RQKTDR0000000000000003";
/// The login node: a stored cycle and a need on a stage that is not there.
const T3: &str = "01M8RQKVD00000000000000004";
/// Spare disks: a blocked stage and a stage that needs it, no note.
const T4: &str = "01M8RQKWC80000000000000005";
/// One stage, not started.
const T5: &str = "01M8RQKXBG0000000000000006";
/// Done, two stages, both done.
const T6: &str = "01M8RQKYAR0000000000000007";
/// A note.
const N1: &str = "01M8RQKRF80000000000000001";

const SAVE: &str = "form[data-draft] > .button-row button[type=submit]";

/// The order of the posted fields: as this page draws them, and as the Workflows page orders
/// the fields of its form (`was` and `drop` are this page's own and go last).
#[derive(Clone, Copy, Debug)]
enum Order {
    Rendered,
    Workflows,
}
const ORDERS: [Order; 2] = [Order::Rendered, Order::Workflows];

/// What a browser posts: the successful controls of the form, the pressed button last.
#[derive(Clone, Debug)]
struct Post {
    action: String,
    fields: Vec<(String, String)>,
}

impl Post {
    fn read(page: &Document, button: &str, order: Order) -> Self {
        let form = page.select("main form[data-draft]");
        assert_eq!(form.length(), 1, "one editor form");
        let mut fields = Vec::new();
        for control in form
            .select("input[name], select[name], textarea[name]")
            .iter()
        {
            let checkable = control.is("input[type=checkbox], input[type=radio]");
            if control.is("[disabled]") || (checkable && !control.is("[checked]")) {
                continue;
            }
            let value = if control.is("textarea") {
                control.text().to_string()
            } else {
                control.attr("value").unwrap_or_default().to_string()
            };
            fields.push((control.attr("name").unwrap().to_string(), value));
        }
        let pressed = form.select(button);
        assert_eq!(pressed.length(), 1, "{button}");
        assert!(!pressed.is("[disabled]"), "{button} is off");
        let action = pressed
            .attr("formaction")
            .or_else(|| form.attr("action"))
            .unwrap()
            .to_string();
        if let Some(name) = pressed.attr("name") {
            fields.push((
                name.to_string(),
                pressed.attr("value").unwrap_or_default().to_string(),
            ));
        }
        if matches!(order, Order::Workflows) {
            let (own, rest): (Vec<_>, Vec<_>) = fields
                .into_iter()
                .partition(|(name, _)| name == "was" || name == "drop");
            fields = rest.into_iter().chain(own).collect();
        }
        Self { action, fields }
    }

    fn values(&self, name: &str) -> Vec<&str> {
        self.fields
            .iter()
            .filter(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
            .collect()
    }

    fn set(&mut self, name: &str, n: usize, value: &str) {
        self.fields
            .iter_mut()
            .filter(|(key, _)| key == name)
            .nth(n)
            .unwrap_or_else(|| panic!("no {name} #{n}"))
            .1 = value.into();
    }

    fn push(&mut self, name: &str, value: &str) {
        self.fields.push((name.into(), value.into()));
    }

    fn remove(&mut self, name: &str, value: &str) {
        let before = self.fields.len();
        self.fields.retain(|(k, v)| !(k == name && v == value));
        assert_eq!(self.fields.len() + 1, before, "no {name}={value}");
    }

    fn without(&mut self, name: &str) {
        self.fields.retain(|(key, _)| key != name);
    }

    fn at(&self, action: &str) -> Self {
        Self {
            action: action.into(),
            fields: self.fields.clone(),
        }
    }
}

async fn send(b: &Browser, post: &Post, status: u16) -> Response {
    let body = url::form_urlencoded::Serializer::new(String::new())
        .extend_pairs(&post.fields)
        .finish();
    b.request("POST", &post.action, &body, status).await
}

async fn page_of(b: &Browser, id: &str) -> Document {
    b.get(&format!("/items/{id}/workflow")).await
}

async fn editor(b: &Browser, id: &str, order: Order) -> (Document, Post) {
    let page = page_of(b, id).await;
    let post = Post::read(&page, SAVE, order);
    (page, post)
}

fn item_id(id: &str) -> ItemId {
    id.parse().unwrap()
}

fn stages(b: &Browser, id: &str) -> Vec<Stage> {
    ops::load_item(&b.store, &item_id(id))
        .unwrap()
        .0
        .todo
        .unwrap()
        .stages
}

fn hash_of(b: &Browser, id: &str) -> Hash {
    b.store
        .read(&DocPath::item(&item_id(id)))
        .unwrap()
        .unwrap()
        .1
}

fn snapshot(b: &Browser) -> (Vec<(DocPath, Hash)>, u64) {
    (b.store.list().unwrap(), b.store.head_seq())
}

fn events(b: &Browser, id: &str) -> Option<Vec<u8>> {
    b.store
        .read(&DocPath::events(&item_id(id)))
        .unwrap()
        .map(|(bytes, _)| bytes)
}

/// The paths written after `seq`, once each, in order of writing.
fn written_since(b: &Browser, seq: u64) -> Vec<String> {
    let mut paths: Vec<String> = Vec::new();
    for change in b.store.feed_changes(seq, 100).unwrap().changes {
        if !paths.contains(&change.path.to_string()) {
            paths.push(change.path.to_string());
        }
    }
    paths
}

fn location(response: &Response) -> String {
    response.headers()[header::LOCATION]
        .to_str()
        .unwrap()
        .to_owned()
}

fn values_of(page: &Document, name: &str) -> Vec<String> {
    page.select(&format!("main form[data-draft] input[name={name}]"))
        .iter()
        .map(|c| c.attr("value").unwrap_or_default().to_string())
        .collect()
}

fn alert(page: &Document) -> String {
    page.select("main p[role=alert]").text().to_string()
}

fn put(b: &Browser, title: &str, own_stages: bool) -> ItemId {
    let new = NewItem {
        title: title.into(),
        kind: Kind::Todo,
        place: Placement::Last(None),
        own_stages,
        ..Default::default()
    };
    ops::create_item(
        &b.store,
        &Index::build(&b.store).unwrap(),
        new,
        "fixture-device",
    )
    .unwrap()
    .0
}

fn edit(b: &Browser, id: &str, edit: StagesEdit) {
    ops::edit_stages(&b.store, &item_id(id), edit, Expect::Any, "other-device").unwrap();
}

#[tokio::test]
async fn the_page_draws_the_editor_with_the_statuses_the_hash_and_one_was_per_stage() {
    for order in ORDERS {
        let b = Browser::new("store-v12", true).await;
        let (page, post) = editor(&b, T1, order).await;
        assert_eq!(
            page.select("main h1").text().as_ref(),
            "Stages of Onboard new user: A. Lovelace"
        );
        assert!(
            page.select("main a[href='/items/01M8RQKSEG0000000000000002']")
                .text()
                .contains("Back to item")
        );
        assert_eq!(
            page.select("[data-origin]").text().as_ref(),
            "Started from workflow New user account. These stages belong to this todo; the workflow is not changed."
        );
        let form = page.select("main form.workflow-editor[data-draft]");
        assert_eq!(
            form.attr("action").unwrap().as_ref(),
            format!("/items/{T1}/workflow")
        );
        assert!(!form.is("[data-unsaved]"));
        assert_eq!(post.values("hash"), [hash_of(&b, T1).to_string()]);
        assert_eq!(post.values("was"), ["s20001", "s20002", "s20003"]);
        assert_eq!(post.values("needs_present"), ["1"]);
        assert_eq!(
            &post.values("stage_id")[..3],
            ["s20001", "s20002", "s20003"]
        );
        assert_eq!(
            &post.values("stage_key")[..3],
            ["s20001", "s20002", "s20003"]
        );
        assert_eq!(
            &post.values("stage_name")[..3],
            [
                "Request Okta PAM OPA",
                "Provision Slurm account",
                "Send welcome mail"
            ]
        );
        assert_eq!(
            post.values("need"),
            ["s20002:s20001", "s20003:s20001", "s20003:s20002"]
        );
        // The blank card that a script copies, and no field that the item does not have.
        assert_eq!(post.values("stage_key")[3], "new");
        assert_eq!(post.values("stage_id")[3], "");
        assert_eq!(post.values("stage_name")[3], "");
        assert!(!page.select("main [name=stage_description], main [name=description], main select, main textarea").exists());
        // The statuses are read-only: on the nodes of the graph and as words in the cards.
        let nodes = page.select("main svg[data-dag] [data-dag-node]");
        assert_eq!(nodes.length(), 3);
        assert_eq!(
            nodes
                .iter()
                .map(|n| n.attr("data-dag-node").unwrap().to_string())
                .collect::<Vec<_>>(),
            ["s20001", "s20002", "s20003"]
        );
        assert!(page.select("main svg[data-dag] .s-done").exists());
        assert!(page.select("main svg[data-dag] .s-in-progress").exists());
        let card = page.select("#stage-1").text();
        assert!(
            card.contains("In progress") && card.contains("has a note"),
            "{card}"
        );
        // Nothing goes, so there is nothing to agree to.
        assert!(page.select("[data-effects]").exists());
        assert!(!page.select("input[name=drop]").exists());
        // Save is the last button that submits, Cancel is a link to the item.
        assert_eq!(page.select(SAVE).text().as_ref(), "Save stages");
        assert_eq!(
            page.select("a[data-cancel]").attr("href").unwrap().as_ref(),
            format!("/items/{T1}")
        );
        // The script's buttons are there and hidden; the row buttons post on their own.
        assert!(page.select("button[name=add_stage][hidden]").exists());
        assert!(page.select("button[name=remove_need][hidden]").exists());
        assert!(page.select("#stage-0 button[value=up]").is("[disabled]"));
        assert!(page.select("#stage-2 button[value=down]").is("[disabled]"));
        assert!(
            !page
                .select("#stage-1 button[value=remove]")
                .is("[disabled]")
        );
    }
}

#[tokio::test]
async fn a_note_has_no_stage_page() {
    let b = Browser::new("store-v12", true).await;
    let (_, post) = editor(&b, T1, Order::Rendered).await;
    let before = snapshot(&b);
    let response = b
        .request("GET", &format!("/items/{N1}/workflow"), "", 404)
        .await;
    assert!(
        document(response)
            .await
            .select("main")
            .text()
            .contains("only a todo has stages")
    );
    let note = post.at(&format!("/items/{N1}/workflow"));
    let response = send(&b, &note, 404).await;
    assert!(
        document(response)
            .await
            .select("main")
            .text()
            .contains("only a todo has stages")
    );
    send(&b, &note.at(&format!("/items/{N1}/workflow/preview")), 404).await;
    assert_eq!(snapshot(&b), before);
}

#[tokio::test]
async fn a_save_writes_the_draft_in_one_write_and_goes_back_to_the_item() {
    for order in ORDERS {
        let b = Browser::new("store-v12", true).await;
        let before = stages(&b, T2);
        let (_, mut post) = editor(&b, T2, order).await;
        post.set("stage_name", 2, "Send the mail");
        post.set("stage_name", 3, "Wrap up");
        post.push("need", "new:s30003");
        let seq = b.store.head_seq();
        let response = send(&b, &post, 303).await;
        assert_eq!(location(&response), format!("/items/{T2}"));
        let after = stages(&b, T2);
        assert_eq!(after.len(), 4);
        assert_eq!(after[0], before[0]);
        assert_eq!(after[1], before[1]);
        assert_eq!(after[2].id, "s30003");
        assert_eq!(after[2].name, "Send the mail");
        assert_eq!(after[2].needs, before[2].needs);
        assert_eq!(after[2].status, StageStatus::NotStarted);
        assert_eq!(after[3].name, "Wrap up");
        assert_eq!(after[3].status, StageStatus::NotStarted);
        assert_eq!(after[3].needs, ["s30003"]);
        assert!(!before.iter().any(|s| s.id == after[3].id));
        assert_eq!(written_since(&b, seq), [format!("items/{T2}.md")]);
        let item = ops::load_item(&b.store, &item_id(T2)).unwrap().0;
        assert_eq!(item.todo.unwrap().workflow.as_deref(), Some("onboarding"));
        // The page now shows what was saved, from a new version.
        let (page, again) = editor(&b, T2, order).await;
        assert_eq!(again.values("was").len(), 4);
        assert_eq!(
            &again.values("stage_name")[..4],
            [
                "Request Okta PAM OPA",
                "Provision Slurm account",
                "Send the mail",
                "Wrap up"
            ]
        );
        assert!(!page.select("form[data-unsaved]").exists());
    }
}

#[tokio::test]
async fn a_save_that_changes_nothing_writes_nothing() {
    for order in ORDERS {
        let b = Browser::new("store-v12", true).await;
        let (_, post) = editor(&b, T1, order).await;
        let before = snapshot(&b);
        let events_before = events(&b, T1);
        let item = b.store.read(&DocPath::item(&item_id(T1))).unwrap().unwrap();
        let response = send(&b, &post, 303).await;
        assert_eq!(location(&response), format!("/items/{T1}"));
        assert_eq!(snapshot(&b), before);
        assert_eq!(events(&b, T1), events_before);
        assert_eq!(
            b.store.read(&DocPath::item(&item_id(T1))).unwrap().unwrap(),
            item
        );
    }
}

#[tokio::test]
async fn a_stale_hash_is_409_even_when_the_draft_equals_the_stored_item() {
    for order in ORDERS {
        let b = Browser::new("store-v12", true).await;
        let (_, post) = editor(&b, T2, order).await;
        // Another writer changes something that is not a stage; the draft still equals the stages.
        let patch = ops::ItemPatch {
            title: Some("Onboard new user: G. Hopper (renamed)".into()),
            ..Default::default()
        };
        ops::update_item(&b.store, &item_id(T2), patch, Expect::Any, "other-device").unwrap();
        let before = snapshot(&b);
        let events_before = events(&b, T2);
        let response = send(&b, &post, 409).await;
        assert_eq!(
            snapshot(&b),
            before,
            "a stale save writes nothing, not even a no-op bump"
        );
        assert_eq!(events(&b, T2), events_before);
        let page = document(response).await;
        assert!(alert(&page).contains("This todo changed after you opened this page"));
        assert!(page.select("main form[data-draft][data-unsaved]").exists());
        // Nothing differs from the item now, so no card is marked and the banner says so.
        assert!(!page.select(".stage-now, .stage-changed").exists());
        assert!(!alert(&page).contains("marked"));
        // The page carries the current version, and saving that is the no-op it should be.
        let retry = Post::read(&page, SAVE, order);
        assert_eq!(retry.values("hash"), [hash_of(&b, T2).to_string()]);
        assert_eq!(retry.values("stage_name"), post.values("stage_name"));
        send(&b, &retry, 303).await;
        assert_eq!(snapshot(&b), before);
    }
}

#[tokio::test]
async fn a_stale_save_keeps_the_typed_draft_and_shows_what_changed_elsewhere() {
    for order in ORDERS {
        let b = Browser::new("store-v12", true).await;
        let (_, mut post) = editor(&b, T1, order).await;
        post.set("stage_name", 0, "Ask Okta");
        post.set("stage_name", 3, "Draft stage");
        // Meanwhile: a stage is added, one is removed and one changes its status.
        edit(
            &b,
            T1,
            StagesEdit::Add {
                name: "Elsewhere stage".into(),
                after: None,
            },
        );
        edit(
            &b,
            T1,
            StagesEdit::Remove {
                stage: "s20003".into(),
            },
        );
        ops::set_stage(
            &b.store,
            &item_id(T1),
            "s20002",
            StageStatus::Blocked,
            Expect::Any,
            "other-device",
        )
        .unwrap();
        let added = stages(&b, T1)
            .into_iter()
            .find(|s| s.name == "Elsewhere stage")
            .unwrap();
        let before = snapshot(&b);
        let page = document(send(&b, &post, 409).await).await;
        assert_eq!(snapshot(&b), before);
        // The draft, as typed.
        let names = values_of(&page, "stage_name");
        assert!(
            names.contains(&"Ask Okta".to_owned()) && names.contains(&"Draft stage".to_owned()),
            "{names:?}"
        );
        assert!(!names.contains(&"Send welcome mail".to_owned()));
        // What changed: the current statuses, the current hash, a card for the stage that
        // nobody saw and the sentence for the one that is gone.
        assert!(page.select("#stage-1").text().contains("Blocked"));
        assert_eq!(values_of(&page, "hash"), [hash_of(&b, T1).to_string()]);
        assert!(page.select("main form[data-draft][data-unsaved]").exists());
        let said = alert(&page);
        assert!(
            said.contains("This todo changed after you opened this page"),
            "{said}"
        );
        assert!(
            said.contains("Removed in the meantime and left out: Send welcome mail"),
            "{said}"
        );
        assert_eq!(page.select("li.stage-card .stage-elsewhere").length(), 1);
        let card = page.select("li.stage-card:has(.stage-elsewhere)");
        assert_eq!(
            card.select("input[name=stage_id]")
                .attr("value")
                .unwrap()
                .as_ref(),
            added.id
        );
        assert_eq!(
            card.select("input[name=stage_name]")
                .attr("value")
                .unwrap()
                .as_ref(),
            "Elsewhere stage"
        );
        assert!(card.text().contains("added elsewhere") || card.text().contains("Added elsewhere"));
        assert!(!values_of(&page, "was").contains(&"s20003".to_owned()));
        assert!(values_of(&page, "was").contains(&added.id));
        // Saving what is shown keeps every one of them.
        let retry = Post::read(&page, SAVE, order);
        send(&b, &retry, 303).await;
        let saved = stages(&b, T1);
        let names: Vec<_> = saved.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "Ask Okta",
                "Provision Slurm account",
                "Draft stage",
                "Elsewhere stage"
            ]
        );
        assert_eq!(saved[1].status, StageStatus::Blocked);
        assert_eq!(
            saved[1].note.as_deref(),
            Some("Waiting for the project code")
        );
        assert_eq!(saved[0].status, StageStatus::Done);
        assert!(saved.iter().all(|s| s.id != "s20003"));
    }
}

#[tokio::test]
async fn a_stage_removed_elsewhere_is_named_and_left_out_and_a_new_one_is_never_dropped() {
    let b = Browser::new("store-v12", true).await;
    let (_, post) = editor(&b, T4, Order::Rendered).await;
    edit(
        &b,
        T4,
        StagesEdit::Remove {
            stage: "s50002".into(),
        },
    );
    edit(
        &b,
        T4,
        StagesEdit::Add {
            name: "Pay".into(),
            after: None,
        },
    );
    let page = document(send(&b, &post, 409).await).await;
    assert!(
        alert(&page).contains("Removed in the meantime and left out: Order"),
        "{}",
        alert(&page)
    );
    assert_eq!(values_of(&page, "stage_name")[0], "Quote");
    assert_eq!(page.select(".stage-elsewhere").length(), 1);
    // A needs line on the removed stage went with it: no chip names it.
    assert!(
        !values_of(&page, "need")
            .iter()
            .any(|n| n.contains("s50002"))
    );
    let retry = Post::read(&page, SAVE, Order::Rendered);
    send(&b, &retry, 303).await;
    let names: Vec<_> = stages(&b, T4).into_iter().map(|s| s.name).collect();
    assert_eq!(names, ["Quote", "Pay"]);
}

/// The 409 redraw of `post` after another writer's `change`: nothing is written, and the page
/// is the draft with the version of now.
async fn stale_after(b: &Browser, id: &str, post: &Post, change: StagesEdit) -> Document {
    edit(b, id, change);
    let before = snapshot(b);
    let events_before = events(b, id);
    let page = document(send(b, post, 409).await).await;
    assert_eq!(snapshot(b), before, "a stale save writes nothing");
    assert_eq!(events(b, id), events_before);
    assert!(page.select("main form[data-draft][data-unsaved]").exists());
    assert_eq!(values_of(&page, "hash"), [hash_of(b, id).to_string()]);
    page
}

fn now_lines(page: &Document) -> Vec<(String, String)> {
    page.select("li.stage-card:has(.stage-now)")
        .iter()
        .map(|card| {
            (
                card.select("input[name=stage_id]")
                    .attr("value")
                    .unwrap()
                    .to_string(),
                card.select(".stage-now").text().to_string(),
            )
        })
        .collect()
}

#[tokio::test]
async fn a_rename_made_elsewhere_marks_the_card_with_the_name_now_and_saving_again_is_the_authors_choice()
 {
    for order in ORDERS {
        let b = Browser::new("store-v12", true).await;
        let (_, post) = editor(&b, T1, order).await;
        let change = StagesEdit::Rename {
            stage: "s20001".into(),
            name: "Renamed by B".into(),
        };
        let page = stale_after(&b, T1, &post, change).await;
        // The draft is as typed, and the card says what the item holds now: nothing else is marked.
        assert_eq!(values_of(&page, "stage_name")[0], "Request Okta PAM OPA");
        assert_eq!(
            now_lines(&page),
            [(
                "s20001".to_owned(),
                "In the item now: named Renamed by B".to_owned()
            )]
        );
        assert!(page.select("#stage-0").is(".stage-changed"));
        assert!(!page.select("#stage-1").is(".stage-changed"));
        let said = alert(&page);
        assert!(
            said.contains("1 card is marked \"In the item now\"")
                && said.contains("saving again writes your draft over it"),
            "{said}"
        );
        // `was` stays ids only.
        assert_eq!(values_of(&page, "was"), ["s20001", "s20002", "s20003"]);
        // Saving the redraw writes the draft over B's name: the author was told.
        let retry = Post::read(&page, SAVE, order);
        send(&b, &retry, 303).await;
        assert_eq!(stages(&b, T1)[0].name, "Request Okta PAM OPA");
    }
}

#[tokio::test]
async fn a_move_made_elsewhere_marks_the_stage_that_moved_with_its_place_now() {
    let b = Browser::new("store-v12", true).await;
    let (_, post) = editor(&b, T1, Order::Rendered).await;
    let change = StagesEdit::Move {
        stage: "s20003".into(),
        to: 0,
    };
    let page = stale_after(&b, T1, &post, change).await;
    assert_eq!(
        now_lines(&page),
        [("s20003".to_owned(), "In the item now: place 1".to_owned())]
    );
    // The draft keeps the order that the author saw.
    assert_eq!(
        &values_of(&page, "stage_id")[..3],
        ["s20001", "s20002", "s20003"]
    );
    assert!(alert(&page).contains("1 card is marked"));
    let retry = Post::read(&page, SAVE, Order::Rendered);
    send(&b, &retry, 303).await;
    let ids: Vec<_> = stages(&b, T1).into_iter().map(|s| s.id).collect();
    assert_eq!(ids, ["s20001", "s20002", "s20003"]);
}

#[tokio::test]
async fn a_change_of_needs_made_elsewhere_marks_the_card_with_the_needs_now() {
    let b = Browser::new("store-v12", true).await;
    let (_, post) = editor(&b, T1, Order::Rendered).await;
    let change = StagesEdit::SetNeeds {
        stage: "s20003".into(),
        needs: vec!["s20001".into()],
    };
    let page = stale_after(&b, T1, &post, change).await;
    assert_eq!(
        now_lines(&page),
        [(
            "s20003".to_owned(),
            "In the item now: needs Request Okta PAM OPA".to_owned()
        )]
    );
    // The chips are the draft's: every one that was ticked still is.
    assert_eq!(
        page.select("main form[data-draft] input[name=need][checked]")
            .length(),
        3
    );
    assert_eq!(
        page.select("#stage-2 input[name=need][checked]").length(),
        2
    );

    let b = Browser::new("store-v12", true).await;
    let (_, post) = editor(&b, T1, Order::Rendered).await;
    let change = StagesEdit::SetNeeds {
        stage: "s20003".into(),
        needs: vec![],
    };
    let page = stale_after(&b, T1, &post, change).await;
    assert_eq!(
        now_lines(&page),
        [(
            "s20003".to_owned(),
            "In the item now: needs none".to_owned()
        )]
    );
}

#[tokio::test]
async fn a_draft_that_equals_the_item_now_marks_nothing_and_a_name_is_shown_as_text() {
    let b = Browser::new("store-v12", true).await;
    let (_, post) = editor(&b, T2, Order::Rendered).await;
    let patch = ops::ItemPatch {
        title: Some("Another title".into()),
        ..Default::default()
    };
    ops::update_item(&b.store, &item_id(T2), patch, Expect::Any, "other-device").unwrap();
    let before = snapshot(&b);
    let page = document(send(&b, &post, 409).await).await;
    assert_eq!(snapshot(&b), before);
    assert!(
        !page
            .select(".stage-now, .stage-changed, .stage-added")
            .exists()
    );
    assert!(!alert(&page).contains("marked"), "{}", alert(&page));

    // A name that is markup is text in the mark.
    let (_, post) = editor(&b, T2, Order::Rendered).await;
    let page = stale_after(
        &b,
        T2,
        &post,
        StagesEdit::Rename {
            stage: "s30001".into(),
            name: "<b>Bold</b> & \"quoted\"".into(),
        },
    )
    .await;
    assert!(!page.select(".stage-now b").exists());
    assert_eq!(
        now_lines(&page),
        [(
            "s30001".to_owned(),
            "In the item now: named <b>Bold</b> & \"quoted\"".to_owned()
        )]
    );
}

#[tokio::test]
async fn dropping_a_stage_with_a_status_or_a_note_needs_the_drop_box() {
    for order in ORDERS {
        let b = Browser::new("store-v12", true).await;
        let (_, mut post) = editor(&b, T1, order).await;
        post.set("stage_name", 1, "");
        let before = snapshot(&b);
        let events_before = events(&b, T1);
        let page = document(send(&b, &post, 422).await).await;
        assert_eq!(snapshot(&b), before);
        assert!(
            alert(&page).contains(
                "tick the box to drop Provision Slurm account, which is in progress and has a note"
            ),
            "{}",
            alert(&page)
        );
        // The draft is kept, with the box that asks for the agreement.
        assert!(page.select("main form[data-draft][data-unsaved]").exists());
        assert_eq!(values_of(&page, "stage_name")[1], "");
        let drop = page.select("input[name=drop][required]");
        assert_eq!(drop.length(), 1);
        assert_eq!(drop.attr("value").unwrap().as_ref(), "s20002");
        assert!(!drop.is("[checked]"));
        assert!(
            page.select("label.stage-drop")
                .text()
                .contains("Drop Provision Slurm account, which is in progress and has a note")
        );
        assert!(page.select("[data-effects]").text().contains(
            "Removes Provision Slurm account, which is in progress and has a note; that is lost."
        ));
        // With the box ticked the write is made, and it is a write of the stages only.
        let mut ticked = Post::read(&page, SAVE, order);
        ticked.push("drop", "s20002");
        let seq = b.store.head_seq();
        send(&b, &ticked, 303).await;
        let saved = stages(&b, T1);
        assert_eq!(
            saved.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(),
            ["s20001", "s20003"]
        );
        assert_eq!(saved[1].needs, ["s20001"]);
        assert_eq!(written_since(&b, seq), [format!("items/{T1}.md")]);
        assert_eq!(
            events(&b, T1),
            events_before,
            "a removed stage writes no stage event"
        );
    }
}

#[tokio::test]
async fn a_stage_with_only_a_note_needs_the_drop_box_and_one_without_history_does_not() {
    let b = Browser::new("store-v12", true).await;
    let (_, mut post) = editor(&b, T2, Order::Rendered).await;
    post.set("stage_name", 0, "");
    let page = document(send(&b, &post, 422).await).await;
    assert!(
        alert(&page).contains("which has a note"),
        "{}",
        alert(&page)
    );
    // No history: not started, no note.
    let (_, mut plain) = editor(&b, T4, Order::Rendered).await;
    plain.set("stage_name", 1, "");
    let seq = b.store.head_seq();
    send(&b, &plain, 303).await;
    assert_eq!(stages(&b, T4).len(), 1);
    assert_eq!(written_since(&b, seq), [format!("items/{T4}.md")]);
}

#[tokio::test]
async fn the_preview_draws_the_draft_and_what_saving_does_and_writes_nothing() {
    for order in ORDERS {
        let b = Browser::new("store-v12", true).await;
        let (_, mut post) = editor(&b, T1, order).await;
        let before = snapshot(&b);
        let preview = post.at(&format!("/items/{T1}/workflow/preview"));
        let response = send(&b, &preview, 200).await;
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        let fragment = document(response).await;
        assert_eq!(fragment.select("svg[data-dag] [data-dag-node]").length(), 3);
        assert!(
            fragment
                .select("[data-effects]")
                .text()
                .contains("Nothing is removed")
        );
        assert!(!fragment.select("input[name=drop]").exists());
        post.set("stage_name", 1, "");
        let preview = post.at(&format!("/items/{T1}/workflow/preview"));
        let fragment = document(send(&b, &preview, 200).await).await;
        assert_eq!(fragment.select("svg[data-dag] [data-dag-node]").length(), 2);
        assert!(fragment.select("[data-effects]").text().contains(
            "Removes Provision Slurm account, which is in progress and has a note; that is lost."
        ));
        assert_eq!(fragment.select("input[name=drop][required]").length(), 1);
        // Another writer's change does not make a preview stale: it writes and checks nothing.
        edit(
            &b,
            T1,
            StagesEdit::Add {
                name: "Elsewhere".into(),
                after: None,
            },
        );
        let moved = snapshot(&b);
        send(&b, &preview, 200).await;
        assert_eq!(snapshot(&b), moved);
        assert_ne!(moved, before);
    }
}

#[tokio::test]
async fn the_effects_name_a_finished_stage_that_now_waits_and_the_save_is_allowed() {
    let b = Browser::new("store-v12", true).await;
    let (_, mut post) = editor(&b, T6, Order::Rendered).await;
    post.set("stage_name", 2, "Verify");
    post.push("need", "s70002:new");
    let preview = post.at(&format!("/items/{T6}/workflow/preview"));
    let fragment = document(send(&b, &preview, 200).await).await;
    let effects = fragment.select("[data-effects]").text();
    assert!(
        effects.contains("Retire is done and now needs Verify, which is not finished."),
        "{effects}"
    );
    assert!(!fragment.select("input[name=drop]").exists());
    send(&b, &post, 303).await;
    let saved = stages(&b, T6);
    assert_eq!(saved.len(), 3);
    assert_eq!(saved[1].status, StageStatus::Done);
    assert_eq!(saved[1].needs, [saved[2].id.clone()]);
    let item = ops::load_item(&b.store, &item_id(T6)).unwrap().0;
    assert_eq!(
        item.todo.unwrap().state,
        TodoState::Open,
        "a todo that gains a stage is open again"
    );
}

#[tokio::test]
async fn a_cycle_is_422_with_the_sentence_and_the_draft() {
    for order in ORDERS {
        let b = Browser::new("store-v12", true).await;
        let (_, mut post) = editor(&b, T2, order).await;
        post.set("stage_name", 1, "Typed rename");
        post.push("need", "s30001:s30003");
        let before = snapshot(&b);
        let page = document(send(&b, &post, 422).await).await;
        assert_eq!(snapshot(&b), before);
        assert!(alert(&page).starts_with("stage cycle"), "{}", alert(&page));
        assert!(page.select("main form[data-draft][data-unsaved]").exists());
        assert_eq!(values_of(&page, "stage_name")[1], "Typed rename");
        assert!(values_of(&page, "need").contains(&"s30001:s30003".to_owned()));
        assert!(page.select("p.workflow-cycle").exists());
        // The version is the one the author started from, so the retry is checked against it.
        assert_eq!(values_of(&page, "hash"), post.values("hash"));
    }
}

#[tokio::test]
async fn a_refusal_names_the_card_and_not_the_key_of_the_op() {
    // A name that is too long, on the second card, with a blank first card that saving drops:
    // the op calls it `todo.stages[0].name` and the page calls it by its card.
    let b = Browser::new("store-v12", true).await;
    let (_, mut post) = editor(&b, T2, Order::Rendered).await;
    post.set("stage_name", 0, "");
    post.push("drop", "s30001");
    post.set("stage_name", 1, &"x".repeat(201));
    let before = snapshot(&b);
    let page = document(send(&b, &post, 422).await).await;
    assert_eq!(snapshot(&b), before);
    let said = alert(&page);
    assert!(!said.contains("todo.stages["), "{said}");
    assert_eq!(
        said,
        format!(
            "Stage 2 ({}…): name: expected 1 to 200 characters",
            "x".repeat(40)
        )
    );
    assert!(
        page.select("#stage-1 input[name=stage_name]")
            .is("[aria-invalid=true]")
    );
    assert_eq!(page.select("[aria-invalid]").length(), 1);
    assert_eq!(values_of(&page, "stage_name")[1], "x".repeat(201));
    assert!(page.select("main form[data-draft][data-unsaved]").exists());

    // More prerequisites than a stage may have: the third of 34 cards, and its needs.
    let b = Browser::new("store-v12", true).await;
    let drafts: Vec<StageDraft> = (0..34)
        .map(|i| StageDraft {
            key: format!("k{i}"),
            id: (i == 0).then(|| "s60001".to_owned()),
            name: format!("Step {i}"),
            needs: vec![],
        })
        .collect();
    ops::replace_stages(
        &b.store,
        &item_id(T5),
        drafts,
        Expect::Any,
        "fixture-device",
    )
    .unwrap();
    let (shown, mut post) = editor(&b, T5, Order::Rendered).await;
    let keys = values_of(&shown, "stage_key");
    assert_eq!(keys.len(), 35, "34 cards and the blank one");
    for (i, other) in keys.iter().enumerate().take(34) {
        if i != 2 {
            post.push("need", &format!("{}:{other}", keys[2]));
        }
    }
    let before = snapshot(&b);
    let page = document(send(&b, &post, 422).await).await;
    assert_eq!(snapshot(&b), before);
    assert_eq!(
        alert(&page),
        "Stage 3 (Step 2): at most 32 distinct prerequisites are allowed"
    );
    assert!(
        page.select("#stage-2 fieldset.stage-needs")
            .is("[aria-invalid=true]")
    );
    assert_eq!(page.select("[aria-invalid]").length(), 1);
    assert_eq!(
        page.select("#stage-2 input[name=need][checked]").length(),
        33
    );

    // The last stage and a cycle keep their own sentences and mark no card.
    let b = Browser::new("store-v12", true).await;
    let (_, mut post) = editor(&b, T5, Order::Rendered).await;
    post.set("stage_name", 0, "");
    let page = document(send(&b, &post, 422).await).await;
    assert!(!alert(&page).contains("todo.stages["));
    assert!(!page.select("[aria-invalid]").exists());
    let (_, mut post) = editor(&b, T2, Order::Rendered).await;
    post.push("need", "s30001:s30003");
    let page = document(send(&b, &post, 422).await).await;
    assert!(alert(&page).starts_with("stage cycle"));
    assert!(!page.select("[aria-invalid]").exists());
}

#[tokio::test]
async fn the_last_stage_stays() {
    for order in ORDERS {
        let b = Browser::new("store-v12", true).await;
        let (page, mut post) = editor(&b, T5, order).await;
        assert!(
            page.select("#stage-0 button[value=remove]")
                .is("[disabled]")
        );
        // A made-up post that takes it away is answered with the op's sentence and the draft.
        post.set("stage_name", 0, "");
        let before = snapshot(&b);
        let page = document(send(&b, &post, 422).await).await;
        assert_eq!(snapshot(&b), before);
        assert!(
            alert(&page).contains("a todo needs at least one stage"),
            "{}",
            alert(&page)
        );
        assert!(page.select("form[data-unsaved]").exists());
        assert_eq!(stages(&b, T5).len(), 1);
    }
}

#[tokio::test]
async fn without_a_script_each_action_posts_the_form_and_the_page_is_drawn_again() {
    for order in ORDERS {
        let b = Browser::new("store-v12", true).await;
        let (page, post) = editor(&b, T2, order).await;
        let before = snapshot(&b);
        let version = post.values("hash")[0].to_owned();
        // ↓ on the first card: the cards change places in the draft, nothing is written.
        let down = Post::read(&page, "#stage-0 button[value=down]", order);
        assert_eq!(down.action, format!("/items/{T2}/workflow?row=s30001"));
        let moved = document(send(&b, &down, 200).await).await;
        assert_eq!(snapshot(&b), before);
        assert_eq!(
            values_of(&moved, "stage_id")[..3],
            ["s30002", "s30001", "s30003"]
        );
        assert!(moved.select("main form[data-draft][data-unsaved]").exists());
        assert_eq!(values_of(&moved, "hash"), std::slice::from_ref(&version));
        assert_eq!(values_of(&moved, "was"), ["s30001", "s30002", "s30003"]);
        // The needs stayed on their stages.
        assert!(values_of(&moved, "need").contains(&"s30002:s30001".to_owned()));
        // ↑ on the last card, then Save, the last button: one write with the order of the draft.
        let up = Post::read(&moved, "#stage-2 button[value=up]", order);
        assert_eq!(up.action, format!("/items/{T2}/workflow?row=s30003"));
        let moved = document(send(&b, &up, 200).await).await;
        assert_eq!(
            values_of(&moved, "stage_id")[..3],
            ["s30002", "s30003", "s30001"]
        );
        let save = Post::read(&moved, SAVE, order);
        assert_eq!(save.action, format!("/items/{T2}/workflow"));
        let seq = b.store.head_seq();
        send(&b, &save, 303).await;
        let ids: Vec<_> = stages(&b, T2).into_iter().map(|s| s.id).collect();
        assert_eq!(ids, ["s30002", "s30003", "s30001"]);
        assert_eq!(written_since(&b, seq), [format!("items/{T2}.md")]);
        // ✕ takes a card out of the draft and its needs with it.
        let (page, _) = editor(&b, T4, order).await;
        let remove = Post::read(&page, "#stage-1 button[value=remove]", order);
        let removed = document(send(&b, &remove, 200).await).await;
        assert_eq!(values_of(&removed, "stage_id")[..1], ["s50001"]);
        assert_eq!(stages(&b, T4).len(), 2);
        send(&b, &Post::read(&removed, SAVE, order), 303).await;
        assert_eq!(stages(&b, T4).len(), 1);
    }
}

#[tokio::test]
async fn the_no_script_add_and_draw_actions_keep_the_draft() {
    let b = Browser::new("store-v12", true).await;
    let (_, mut post) = editor(&b, T2, Order::Rendered).await;
    post.set("stage_name", 0, "Typed first");
    let before = snapshot(&b);
    let mut add = post.at(&format!("/items/{T2}/workflow"));
    add.push("action", "add");
    let page = document(send(&b, &add, 200).await).await;
    assert_eq!(snapshot(&b), before);
    let names = values_of(&page, "stage_name");
    assert_eq!(names[0], "Typed first");
    assert!(names.contains(&"New stage".to_owned()));
    assert_eq!(
        page.select("li.stage-card").length(),
        5,
        "three, the new one and a blank card"
    );
    let mut draw = post.at(&format!("/items/{T2}/workflow"));
    draw.push("action", "draw");
    let page = document(send(&b, &draw, 200).await).await;
    assert_eq!(values_of(&page, "stage_name")[0], "Typed first");
    // The new card is saved with the name it was given.
    send(&b, &Post::read(&page, SAVE, Order::Rendered), 303).await;
    assert_eq!(stages(&b, T2)[0].name, "Typed first");
}

#[tokio::test]
async fn the_blank_card_has_its_buttons_off_unseen_and_named_and_the_others_are_as_before() {
    let b = Browser::new("store-v12", true).await;
    let page = page_of(&b, T2).await;
    // The script copies this card, so the buttons stay in it: off, in a hidden group, with a name.
    let group = page.select("#stage-add [role=group]");
    assert!(group.is("[hidden]"));
    assert_eq!(group.attr("aria-label").unwrap().as_ref(), "New stage");
    let buttons = page.select("#stage-add button[name=action]");
    assert_eq!(buttons.length(), 3);
    for button in buttons.iter() {
        assert!(button.is("[disabled]"), "{}", button.html());
        let label = button.attr("aria-label").unwrap();
        assert!(
            label.ends_with("the new stage")
                || label.ends_with("the new stage up")
                || label.ends_with("the new stage down"),
            "{label}"
        );
        assert!(
            !label.contains("stage  ") && !label.ends_with(' '),
            "{label:?}"
        );
    }
    // A stage has its group, its numbers and its working buttons.
    let group = page.select("#stage-1 [role=group]");
    assert!(!group.is("[hidden]"));
    assert_eq!(group.attr("aria-label").unwrap().as_ref(), "Stage 2");
    assert_eq!(
        page.select("#stage-1 button[value=remove]")
            .attr("aria-label")
            .unwrap()
            .as_ref(),
        "Remove stage 2"
    );
    assert!(
        !page
            .select("#stage-1 button[value=remove]")
            .is("[disabled]")
    );
}

#[tokio::test]
async fn drop_takes_stage_ids_only_and_a_form_no_page_drew_is_refused_with_the_draft() {
    // `drop` names a stage: a box that says "1", "on" or "true" drops nothing the page did not ask.
    for value in ["1", "on", "true", "s99999"] {
        let b = Browser::new("store-v12", true).await;
        let (_, mut post) = editor(&b, T2, Order::Rendered).await;
        post.set("stage_name", 0, "");
        post.push("drop", value);
        let before = snapshot(&b);
        let page = document(send(&b, &post, 422).await).await;
        assert_eq!(snapshot(&b), before, "{value}");
        assert!(alert(&page).starts_with("tick the box to drop"), "{value}");
        let boxes = page.select("input[name=drop]");
        assert_eq!(boxes.length(), 1, "one box for the one stage that goes");
        assert_eq!(boxes.attr("value").unwrap().as_ref(), "s30001");
        assert!(!boxes.is("[checked]"));
    }
    let b = Browser::new("store-v12", true).await;
    let (_, mut post) = editor(&b, T2, Order::Rendered).await;
    post.set("stage_name", 0, "");
    post.push("drop", "s30001");
    send(&b, &post, 303).await;
    assert_eq!(stages(&b, T2).len(), 2);

    // Two cards with one key, and a need that names a key that no card has: 422 with every typed
    // text, the sentences of the Workflows page, and nothing written.
    for order in ORDERS {
        let b = Browser::new("store-v12", true).await;
        let (_, post) = editor(&b, T2, order).await;
        let before = snapshot(&b);
        let mut twice = post.clone();
        twice.set("stage_name", 2, "Typed third");
        let first = twice.values("stage_key")[0].to_owned();
        twice.set("stage_key", 1, &first);
        let page = document(send(&b, &twice, 422).await).await;
        assert_eq!(snapshot(&b), before);
        assert_eq!(alert(&page), format!("repeated stage key {first}"));
        assert!(page.select("main form[data-draft][data-unsaved]").exists());
        assert_eq!(values_of(&page, "stage_name")[2], "Typed third");
        assert_eq!(values_of(&page, "hash"), post.values("hash"));
        let keys = values_of(&page, "stage_key");
        let distinct: std::collections::HashSet<&String> = keys.iter().collect();
        assert_eq!(distinct.len(), keys.len(), "the page draws unique keys");
        // The preview refuses the same form, and a row button draws it again as it is.
        let preview = twice.at(&format!("/items/{T2}/workflow/preview"));
        let fragment = document(send(&b, &preview, 422).await).await;
        assert!(
            fragment
                .select("p[role=alert]")
                .text()
                .contains("repeated stage key")
        );
        let mut button = twice.at(&format!("/items/{T2}/workflow?row={first}"));
        button.push("action", "remove");
        let page = document(send(&b, &button, 422).await).await;
        assert_eq!(
            values_of(&page, "stage_name").len(),
            4,
            "no card was removed"
        );
        assert!(alert(&page).starts_with("repeated stage key"));

        let mut unknown = post.clone();
        unknown.set("stage_name", 0, "Typed first");
        unknown.push("need", &format!("{first}:nokey"));
        let page = document(send(&b, &unknown, 422).await).await;
        assert_eq!(snapshot(&b), before);
        assert_eq!(
            alert(&page),
            format!("unknown stage key in need \"{first}:nokey\"")
        );
        assert_eq!(values_of(&page, "stage_name")[0], "Typed first");
        assert!(page.select("main form[data-draft][data-unsaved]").exists());
        let preview = unknown.at(&format!("/items/{T2}/workflow/preview"));
        let fragment = document(send(&b, &preview, 422).await).await;
        assert!(
            fragment
                .select("p[role=alert]")
                .text()
                .contains("unknown stage key")
        );
    }
}

#[tokio::test]
async fn a_made_up_post_is_refused_and_writes_nothing() {
    let b = Browser::new("store-v12", true).await;
    let (_, post) = editor(&b, T2, Order::Rendered).await;
    let before = snapshot(&b);
    let mut action = post.at(&format!("/items/{T2}/workflow"));
    action.push("action", "sideways");
    send(&b, &action, 400).await;
    let mut no_row = post.at(&format!("/items/{T2}/workflow"));
    no_row.push("action", "up");
    send(&b, &no_row, 400).await;
    let mut unknown_row = post.at(&format!("/items/{T2}/workflow?row=nowhere"));
    unknown_row.push("action", "up");
    send(&b, &unknown_row, 400).await;
    let mut no_hash = post.clone();
    no_hash.without("hash");
    // A version that cannot be read is a version nobody saw: stale, not a different refusal.
    let page = document(send(&b, &no_hash, 409).await).await;
    assert!(alert(&page).contains("This todo changed after you opened this page"));
    let mut bad_hash = post.clone();
    bad_hash.set("hash", 0, "not a hash");
    send(&b, &bad_hash, 409).await;
    let mut unknown_id = post.clone();
    unknown_id.set("stage_id", 0, "zzzzzz");
    send(&b, &unknown_id, 422).await;
    let mut repeated_id = post.clone();
    repeated_id.set("stage_id", 1, "s30001");
    send(&b, &repeated_id, 422).await;
    assert_eq!(snapshot(&b), before);
    // A box for no stage drops nothing.
    let mut stray = post.clone();
    stray.push("drop", "s99999");
    send(&b, &stray, 303).await;
    assert_eq!(snapshot(&b), before);
}

#[tokio::test]
async fn an_unreadable_hash_is_stale_and_no_redraw_ever_invents_a_version() {
    let added = StagesEdit::Add {
        name: "Added by B".into(),
        after: None,
    };
    // A save: the redraw puts back what the author never saw, names it, and carries the version
    // of now; saving that keeps it.
    for bad in ["zz", ""] {
        let b = Browser::new("store-v12", true).await;
        let (_, mut post) = editor(&b, T4, Order::Rendered).await;
        edit(&b, T4, added.clone());
        let before = snapshot(&b);
        post.set("hash", 0, bad);
        let page = document(send(&b, &post, 409).await).await;
        assert_eq!(snapshot(&b), before);
        assert!(alert(&page).contains("This todo changed after you opened this page"));
        assert_eq!(page.select("li.stage-card .stage-elsewhere").length(), 1);
        assert_eq!(values_of(&page, "hash"), [hash_of(&b, T4).to_string()]);
        let retry = Post::read(&page, SAVE, Order::Rendered);
        send(&b, &retry, 303).await;
        let names: Vec<_> = stages(&b, T4).into_iter().map(|s| s.name).collect();
        assert_eq!(names, ["Quote", "Order", "Added by B"]);
    }
    // An action that draws the page again keeps the hash as it came, absent or not: the next
    // save is refused as stale, and then it puts the stage back.
    for action in ["draw", "add"] {
        for bad in [Some("zz"), None] {
            let b = Browser::new("store-v12", true).await;
            let (_, mut post) = editor(&b, T4, Order::Rendered).await;
            edit(&b, T4, added.clone());
            match bad {
                Some(text) => post.set("hash", 0, text),
                None => post.without("hash"),
            }
            let mut again = post.at(&format!("/items/{T4}/workflow"));
            again.push("action", action);
            let page = document(send(&b, &again, 200).await).await;
            assert_eq!(values_of(&page, "hash"), [bad.unwrap_or_default()]);
            let retry = Post::read(&page, SAVE, Order::Rendered);
            let page = document(send(&b, &retry, 409).await).await;
            assert_eq!(page.select("li.stage-card .stage-elsewhere").length(), 1);
            let retry = Post::read(&page, SAVE, Order::Rendered);
            send(&b, &retry, 303).await;
            let names: Vec<_> = stages(&b, T4).into_iter().map(|s| s.name).collect();
            assert!(names.contains(&"Added by B".to_owned()), "{names:?}");
        }
    }
}

/// A page of 200 stages is about 4.4 MB (a chip for every pair of cards), more than `document`
/// reads.
async fn big_document(response: Response) -> Document {
    let bytes = axum::body::to_bytes(response.into_body(), 32 << 20)
        .await
        .unwrap();
    Document::from(std::str::from_utf8(&bytes).unwrap())
}

fn two_hundred_stages(b: &Browser, id: &str, first: &str) {
    let drafts: Vec<StageDraft> = (0..200)
        .map(|i| StageDraft {
            key: format!("k{i}"),
            id: (i == 0).then(|| first.to_owned()),
            name: format!("Stage {i}"),
            needs: vec![],
        })
        .collect();
    ops::replace_stages(
        &b.store,
        &item_id(id),
        drafts,
        Expect::Any,
        "fixture-device",
    )
    .unwrap();
}

#[tokio::test]
async fn at_the_bound_nothing_can_be_added_and_a_form_over_it_keeps_every_typed_text() {
    let b = Browser::new("store-v12", true).await;
    two_hundred_stages(&b, T5, "s60001");
    let response = b
        .request("GET", &format!("/items/{T5}/workflow"), "", 200)
        .await;
    let page = big_document(response).await;
    let post = Post::read(&page, SAVE, Order::Rendered);
    // At 200 there is no blank card and "Add stage" is off, with the reason beside the cards.
    assert_eq!(page.select("li.stage-card").length(), 200);
    assert!(!page.select("#stage-add").exists());
    assert!(page.select("button[name=add_stage]").is("[disabled]"));
    let html = page.html().to_string();
    let at = html
        .find("value=\"add\"")
        .expect("the no-script add button");
    assert!(
        html[at..at + 160].contains("disabled"),
        "{}",
        &html[at..at + 160]
    );
    assert!(page.select("p.stage-limit").text().contains("at most 200"));
    // An add that a made-up post sends is refused with the draft drawn again.
    let before = snapshot(&b);
    let mut typed = post.clone();
    typed.set("stage_name", 3, "Typed rename");
    let mut add = typed.at(&format!("/items/{T5}/workflow"));
    add.push("action", "add");
    let refused = big_document(send(&b, &add, 422).await).await;
    assert_eq!(refused.select("li.stage-card").length(), 200);
    assert_eq!(values_of(&refused, "stage_name")[3], "Typed rename");
    assert!(
        alert(&refused).contains("at most 200 stages"),
        "{}",
        alert(&refused)
    );
    assert!(
        refused
            .select("main form[data-draft][data-unsaved]")
            .exists()
    );

    // A script can still add a card: 201 cards, a rename, and Save.
    let mut over = typed.clone();
    over.push("stage_id", "");
    over.push("stage_key", "new-1");
    over.push("stage_name", "Typed new");
    let page = document(send(&b, &over, 422).await).await;
    assert_eq!(snapshot(&b), before, "nothing is written");
    let names = values_of(&page, "stage_name");
    assert_eq!(names.len(), 201);
    assert!(names.contains(&"Typed rename".to_owned()) && names.contains(&"Typed new".to_owned()));
    assert!(page.select("main form[data-draft][data-unsaved]").exists());
    assert!(
        alert(&page).contains("at most 200 stages; this one has 201"),
        "{}",
        alert(&page)
    );
    // The graph cannot be drawn for 201 stages, and the page says so instead of drawing one.
    assert!(!page.select("svg[data-dag] [data-dag-node]").exists());
    assert!(
        page.select("main")
            .text()
            .contains("Too many stages to draw")
    );
    // The needs are kept as hidden fields, not drawn as a chip for every pair of cards.
    assert!(page.select("input[type=checkbox][name=need]").length() == 0);
    // A row button on the form that is over the bound answers with the form again, and the
    // button that takes a card away brings it back under the bound.
    let up = Post::read(&page, "#stage-5 button[value=up]", Order::Rendered);
    let again = document(send(&b, &up, 422).await).await;
    assert_eq!(values_of(&again, "stage_name").len(), 201);
    assert!(values_of(&again, "stage_name").contains(&"Typed new".to_owned()));
    let remove = Post::read(&page, "#stage-10 button[value=remove]", Order::Rendered);
    let under = big_document(send(&b, &remove, 200).await).await;
    assert_eq!(under.select("li.stage-card").length(), 200);
    assert!(!under.select("p[role=alert]").exists());
    assert_eq!(snapshot(&b), before);
    send(&b, &Post::read(&under, SAVE, Order::Rendered), 303).await;
    let saved: Vec<_> = stages(&b, T5).into_iter().map(|s| s.name).collect();
    assert_eq!(saved.len(), 200);
    assert!(saved.contains(&"Typed rename".to_owned()) && saved.contains(&"Typed new".to_owned()));
    assert!(!saved.contains(&"Stage 10".to_owned()));
}

/// The post of a script: the rows of `blank` stay in the form with no name (that is how the
/// script removes a stored stage) and a row for each name in `added`.
fn scripted(post: &Post, blank: &[usize], added: &[&str]) -> Post {
    let mut script = post.clone();
    for &row in blank {
        script.set("stage_name", row, "");
    }
    for (n, name) in added.iter().enumerate() {
        script.push("stage_id", "");
        script.push("stage_key", &format!("new-{}", n + 1));
        script.push("stage_name", name);
    }
    script
}

async fn big_editor(b: &Browser, id: &str) -> (Document, Post) {
    let response = b
        .request("GET", &format!("/items/{id}/workflow"), "", 200)
        .await;
    let page = big_document(response).await;
    let post = Post::read(&page, SAVE, Order::Rendered);
    (page, post)
}

// C156-1: a row with no name is a stage that goes, not a stage of the draft. At 200 stages a
// script that takes one away and puts another in its place posts 201 rows that name 200 stages.
#[tokio::test]
async fn at_200_stages_a_script_can_take_one_away_and_put_another_in_its_place() {
    let b = Browser::new("store-v12", true).await;
    two_hundred_stages(&b, T5, "s60001");
    let first = stages(&b, T5);
    ops::set_stage(
        &b.store,
        &item_id(T5),
        &first[7].id,
        StageStatus::InProgress,
        Expect::Any,
        "fixture-device",
    )
    .unwrap();
    edit(
        &b,
        T5,
        StagesEdit::SetNote {
            stage: first[8].id.clone(),
            note: Some("keep this".into()),
        },
    );
    let old = stages(&b, T5);
    let (_, post) = big_editor(&b, T5).await;
    let mut script = scripted(&post, &[5], &["Typed new"]);
    script.set("stage_name", 3, "Typed rename");
    assert_eq!(script.values("stage_name").len(), 201);
    let seq = b.store.head_seq();
    send(&b, &script, 303).await;
    assert_eq!(written_since(&b, seq), [format!("items/{T5}.md")]);

    let now = stages(&b, T5);
    assert_eq!(now.len(), 200);
    assert!(now.iter().all(|s| s.id != old[5].id), "the blanked stage");
    let last = now.last().unwrap();
    assert_eq!(last.name, "Typed new");
    assert_eq!(last.status, StageStatus::NotStarted);
    assert!(old.iter().all(|s| s.id != last.id));
    assert_eq!(now[3].id, old[3].id);
    assert_eq!(now[3].name, "Typed rename");
    // Every other stage is as it was, in its place, with its status, note and needs.
    let rest = |list: &[Stage]| -> Vec<_> {
        list.iter()
            .enumerate()
            .filter(|(i, s)| *i != 3 && s.id != old[5].id && s.name != "Typed new")
            .map(|(_, s)| {
                (
                    s.id.clone(),
                    s.name.clone(),
                    s.status,
                    s.note.clone(),
                    s.needs.clone(),
                )
            })
            .collect()
    };
    assert_eq!(rest(&now).len(), 198);
    let mut expected = rest(&old);
    expected.retain(|(id, ..)| *id != old[3].id);
    let mut got = rest(&now);
    got.retain(|(id, ..)| *id != old[3].id);
    assert_eq!(got, expected);
    let kept = |id: &str| now.iter().find(|s| s.id == id).unwrap();
    assert_eq!(kept(&old[7].id).status, StageStatus::InProgress);
    assert_eq!(kept(&old[8].id).note.as_deref(), Some("keep this"));
}

// C156-1: the bound counts the stages that the draft names; the rows that name none do not count,
// and a draft over it keeps every typed text and can be brought under it with or without a script.
#[tokio::test]
async fn a_draft_over_the_bound_counts_what_it_names_and_can_be_brought_under_it() {
    let b = Browser::new("store-v12", true).await;
    two_hundred_stages(&b, T5, "s60001");
    let (_, post) = big_editor(&b, T5).await;
    // One row blanked and two new ones: 202 rows, 201 stages named.
    let mut over = scripted(&post, &[5], &["Typed new 1", "Typed new 2"]);
    over.set("stage_name", 3, "Typed rename");
    let before = snapshot(&b);
    let refused = big_document(send(&b, &over, 422).await).await;
    assert_eq!(snapshot(&b), before, "nothing is written");
    assert!(
        alert(&refused).contains("at most 200 stages; this one has 201: remove 1 before you save"),
        "{}",
        alert(&refused)
    );
    let names = values_of(&refused, "stage_name");
    assert_eq!(names.len(), 202);
    for typed in ["Typed rename", "Typed new 1", "Typed new 2"] {
        assert!(names.contains(&typed.to_owned()), "{typed}");
    }
    assert_eq!(names[5], "", "the removed stage stays a card with no name");
    assert!(
        refused
            .select("main form[data-draft][data-unsaved]")
            .exists()
    );
    let preview = over.at(&format!("/items/{T5}/workflow/preview"));
    let fragment = document(send(&b, &preview, 422).await).await;
    assert!(
        fragment
            .select("p[role=alert]")
            .text()
            .contains("this one has 201"),
        "{}",
        fragment.html()
    );
    // Without a script: a row button takes a card away, and the page is under the bound.
    let remove = Post::read(&refused, "#stage-10 button[value=remove]", Order::Rendered);
    let under = big_document(send(&b, &remove, 200).await).await;
    assert!(!under.select("p[role=alert]").exists(), "{}", alert(&under));
    assert_eq!(snapshot(&b), before);
    send(&b, &Post::read(&under, SAVE, Order::Rendered), 303).await;
    let saved: Vec<_> = stages(&b, T5).into_iter().map(|s| s.name).collect();
    assert_eq!(saved.len(), 200);
    for typed in ["Typed rename", "Typed new 1", "Typed new 2"] {
        assert!(saved.contains(&typed.to_owned()), "{typed}");
    }
    assert!(!saved.contains(&"Stage 5".to_owned()) && !saved.contains(&"Stage 10".to_owned()));

    // With a script: one more blanked row, which is what its "✕" does, and the save is not refused.
    let b = Browser::new("store-v12", true).await;
    two_hundred_stages(&b, T5, "s60001");
    let (_, post) = big_editor(&b, T5).await;
    let mut script = scripted(&post, &[5, 10], &["Typed new 1", "Typed new 2"]);
    script.set("stage_name", 3, "Typed rename");
    send(&b, &script, 303).await;
    let saved: Vec<_> = stages(&b, T5).into_iter().map(|s| s.name).collect();
    assert_eq!(saved.len(), 200);
    assert!(
        saved.contains(&"Typed rename".to_owned()) && saved.contains(&"Typed new 2".to_owned())
    );
}

// C156-1: stages that another writer added can take a draft over the bound; the page that says
// the item changed offers the way back under it, and the save that follows is not refused again.
#[tokio::test]
async fn a_stale_save_that_goes_over_the_bound_can_be_brought_under_it() {
    for script in [false, true] {
        let b = Browser::new("store-v12", true).await;
        two_hundred_stages(&b, T5, "s60001");
        let (_, post) = big_editor(&b, T5).await;
        for name in ["Added by B 1", "Added by B 2"] {
            edit(
                &b,
                T5,
                StagesEdit::Add {
                    name: name.into(),
                    after: None,
                },
            );
        }
        let before = snapshot(&b);
        let mut typed = post.clone();
        typed.set("stage_name", 3, "Typed rename");
        let stale = big_document(send(&b, &typed, 409).await).await;
        assert_eq!(snapshot(&b), before);
        assert_eq!(stale.select("li.stage-card .stage-elsewhere").length(), 2);
        assert!(
            alert(&stale).contains("The draft names 202 stages and the page saves at most 200: remove 2 before you save"),
            "{}",
            alert(&stale)
        );
        assert_eq!(values_of(&stale, "hash"), [hash_of(&b, T5).to_string()]);
        let retry = Post::read(&stale, SAVE, Order::Rendered);
        let page = if script {
            // "✕" on two cards: their rows stay with no name. One is not enough.
            let mut one = retry.clone();
            one.set("stage_name", 10, "");
            let page = big_document(send(&b, &one, 422).await).await;
            assert!(
                alert(&page).contains("this one has 201: remove 1"),
                "{}",
                alert(&page)
            );
            assert_eq!(values_of(&page, "stage_name")[3], "Typed rename");
            let mut two = Post::read(&page, SAVE, Order::Rendered);
            two.set("stage_name", 11, "");
            two
        } else {
            // The first card to go leaves 201 stages (422 and the page again), the second 200.
            let mut page = stale;
            for status in [422, 200] {
                let remove = Post::read(&page, "#stage-10 button[value=remove]", Order::Rendered);
                page = big_document(send(&b, &remove, status).await).await;
            }
            assert!(!page.select("p[role=alert]").exists(), "{}", alert(&page));
            Post::read(&page, SAVE, Order::Rendered)
        };
        send(&b, &page, 303).await;
        let saved: Vec<_> = stages(&b, T5).into_iter().map(|s| s.name).collect();
        assert_eq!(saved.len(), 200, "script: {script}");
        assert!(saved.contains(&"Typed rename".to_owned()));
        assert!(
            saved.contains(&"Added by B 1".to_owned())
                && saved.contains(&"Added by B 2".to_owned())
        );
        assert!(!saved.contains(&"Stage 10".to_owned()) && !saved.contains(&"Stage 11".to_owned()));
    }
}

// C156-1: the rows that name nothing are bounded too, so that no post makes the page draw an
// unbounded form: more than 400 rows are refused with a plain page, whatever they name.
#[tokio::test]
async fn a_post_of_more_than_400_rows_is_never_drawn_again() {
    let b = Browser::new("store-v12", true).await;
    let (_, post) = editor(&b, T5, Order::Rendered).await;
    let padded = |total: usize| {
        let mut long = post.clone();
        for i in long.values("stage_key").len()..total {
            long.push("stage_id", "");
            long.push("stage_key", &format!("pad-{i}"));
            long.push("stage_name", "");
        }
        long
    };
    let before = snapshot(&b);
    let over = padded(401);
    let page = document(send(&b, &over, 422).await).await;
    assert!(
        page.select("main")
            .text()
            .contains("at most 400 rows; this one has 401"),
        "{}",
        page.select("main").text()
    );
    assert!(!page.select("form[data-draft]").exists());
    let mut button = over.at(&format!("/items/{T5}/workflow?row=pad-9"));
    button.push("action", "remove");
    let page = document(send(&b, &button, 422).await).await;
    assert!(!page.select("form[data-draft]").exists());
    let preview = over.at(&format!("/items/{T5}/workflow/preview"));
    let fragment = document(send(&b, &preview, 422).await).await;
    assert!(
        fragment
            .select("p[role=alert]")
            .text()
            .contains("at most 400 rows")
    );
    assert_eq!(snapshot(&b), before, "nothing is written");
    // The bound itself is a form that saves: the rows that name nothing are not stages.
    send(&b, &padded(400), 303).await;
    assert_eq!(stages(&b, T5).len(), 1);
}

#[tokio::test]
async fn too_many_stages_are_refused_before_anything_is_drawn_or_written() {
    let b = Browser::new("store-v12", true).await;
    let (_, post) = editor(&b, T5, Order::Rendered).await;
    let mut big = post.clone();
    for i in 0..201 {
        big.push("stage_id", "");
        big.push("stage_key", &format!("new-{i}"));
        big.push("stage_name", &format!("Stage {i}"));
    }
    let before = snapshot(&b);
    let preview = big.at(&format!("/items/{T5}/workflow/preview"));
    let response = send(&b, &preview, 422).await;
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    assert!(
        document(response)
            .await
            .select("p[role=alert]")
            .text()
            .contains("at most 200 stages")
    );
    let page = document(send(&b, &big, 422).await).await;
    assert!(page.select("main").text().contains("at most 200 stages"));
    assert_eq!(snapshot(&b), before);
    // A todo that already holds more than the page can draw says so and points to the CLI.
    let drafts: Vec<StageDraft> = (0..201)
        .map(|i| StageDraft {
            key: format!("k{i}"),
            id: (i == 0).then(|| "s60001".to_owned()),
            name: format!("Stage {i}"),
            needs: vec![],
        })
        .collect();
    ops::replace_stages(
        &b.store,
        &item_id(T5),
        drafts,
        Expect::Any,
        "fixture-device",
    )
    .unwrap();
    let response = b
        .request("GET", &format!("/items/{T5}/workflow"), "", 422)
        .await;
    let page = document(response).await;
    assert!(
        page.select("main")
            .text()
            .contains("this todo has 201 stages")
    );
    assert!(page.select("main").text().contains("noted todo stage"));
}

#[tokio::test]
async fn stored_damage_is_drawn_and_never_blocks_a_save_and_the_page_can_repair_it() {
    let b = Browser::new("store-v12", true).await;
    let (page, post) = editor(&b, T3, Order::Rendered).await;
    // The need on a stage that is not there is not drawn; the cycle is, with its sentence.
    assert!(!post.values("need").iter().any(|n| n.contains("zzzzzz")));
    assert_eq!(
        post.values("need"),
        ["s40002:s40003", "s40003:s40002"],
        "both edges of the stored cycle"
    );
    assert!(page.select("p.workflow-cycle").exists());
    // The list says in one line that the need that cannot be drawn is dropped by this save.
    let effects = page.select("[data-effects]").text().to_string();
    assert!(
        effects
            .contains("Drain needs a stage that is no longer in the list; saving drops that need."),
        "{effects}"
    );
    assert_eq!(
        effects.matches("no longer in the list").count(),
        1,
        "{effects}"
    );
    assert!(!effects.contains("Nothing is removed"), "{effects}");
    // A save of the draft as drawn is not refused for damage that was already stored: the
    // need that cannot be drawn goes, the cycle stays, one write.
    let seq = b.store.head_seq();
    send(&b, &post, 303).await;
    assert_eq!(written_since(&b, seq), [format!("items/{T3}.md")]);
    let saved = stages(&b, T3);
    assert_eq!(saved[0].needs, Vec::<String>::new());
    assert_eq!(saved[1].needs, ["s40003"]);
    assert_eq!(saved[2].needs, ["s40002"]);
    // The edge that is taken off the page is taken off the item, and the stage keeps its status.
    let (page, mut post) = editor(&b, T3, Order::Rendered).await;
    assert!(page.select("p.workflow-cycle").exists());
    post.remove("need", "s40002:s40003");
    send(&b, &post, 303).await;
    let saved = stages(&b, T3);
    assert_eq!(saved[1].needs, Vec::<String>::new());
    assert_eq!(saved[2].needs, ["s40002"]);
    assert_eq!(saved[1].status, StageStatus::InProgress);
    assert!(!page_of(&b, T3).await.select("p.workflow-cycle").exists());
}

/// Writes the item's file with one stage name made empty, as a hand edit would.
fn blank_name(b: &Browser, id: &str, name: &str) {
    let path = b.store.dir().join(format!("items/{id}.md"));
    let text = std::fs::read_to_string(&path).unwrap();
    let wanted = format!("name = \"{name}\"");
    assert!(text.contains(&wanted), "{name} is in {id}");
    std::fs::write(&path, text.replace(&wanted, "name = \"\"")).unwrap();
}

#[tokio::test]
async fn a_stage_stored_without_a_name_is_called_so_and_saving_does_not_pretend_to_keep_it() {
    // No history: the card says what saving does, and "Nothing is removed" is not said.
    let b = Browser::new("store-v12", true).await;
    blank_name(&b, T4, "Order");
    let (page, post) = editor(&b, T4, Order::Rendered).await;
    let card = page.select("#stage-1");
    assert!(
        card.text()
            .contains("This stage has no name: type one, or saving removes it"),
        "{}",
        card.text()
    );
    assert!(!page.select("#stage-0 .stage-nameless").exists());
    assert!(!page.select("#stage-add .stage-nameless").exists());
    let effects = page.select("[data-effects]").text().to_string();
    assert!(
        effects.contains("Removes the stage with no name."),
        "{effects}"
    );
    assert!(!effects.contains("Nothing is removed"), "{effects}");
    assert!(!effects.contains("Removes ,") && !effects.contains("Removes ."));
    assert!(!page.select("input[name=drop]").exists());
    // The preview of the same draft says the same, and a name typed on the card ends the removal.
    let preview = post.at(&format!("/items/{T4}/workflow/preview"));
    let fragment = document(send(&b, &preview, 200).await).await;
    assert!(
        fragment
            .select("[data-effects]")
            .text()
            .contains("Removes the stage with no name.")
    );
    let mut named = post.clone();
    named.set("stage_name", 1, "Order again");
    let preview = named.at(&format!("/items/{T4}/workflow/preview"));
    let fragment = document(send(&b, &preview, 200).await).await;
    let effects = fragment.select("[data-effects]").text().to_string();
    assert!(effects.contains("Nothing is removed"), "{effects}");
    // Saving the page as drawn removes the stage: the page said so.
    let seq = b.store.head_seq();
    send(&b, &post, 303).await;
    assert_eq!(stages(&b, T4).len(), 1);
    assert_eq!(written_since(&b, seq), [format!("items/{T4}.md")]);

    // With history: the box and the list call it "the stage with no name", never "Removes , ".
    let b = Browser::new("store-v12", true).await;
    blank_name(&b, T1, "Provision Slurm account");
    let (page, post) = editor(&b, T1, Order::Rendered).await;
    let effects = page.select("[data-effects]").text().to_string();
    assert!(
        effects.contains(
            "Removes the stage with no name, which is in progress and has a note; that is lost."
        ),
        "{effects}"
    );
    assert!(!effects.contains("Removes ,"), "{effects}");
    assert!(
        page.select("label.stage-drop")
            .text()
            .contains("Drop the stage with no name, which is in progress and has a note"),
        "{}",
        page.select("label.stage-drop").text()
    );
    assert_eq!(page.select("input[name=drop][required]").length(), 1);
    let before = snapshot(&b);
    let refused = document(send(&b, &post, 422).await).await;
    assert_eq!(snapshot(&b), before);
    assert_eq!(
        alert(&refused),
        "tick the box to drop the stage with no name, which is in progress and has a note"
    );
    assert!(refused.select("#stage-1 .stage-nameless").exists());
    assert!(
        refused
            .select("main form[data-draft][data-unsaved]")
            .exists()
    );
    // A name typed on the card keeps the stage and its history, and needs no box.
    let mut keep = post.clone();
    keep.set("stage_name", 1, "Provision accounts");
    send(&b, &keep, 303).await;
    let saved = stages(&b, T1);
    assert_eq!(saved.len(), 3);
    assert_eq!(saved[1].name, "Provision accounts");
    assert_eq!(saved[1].status, StageStatus::InProgress);
}

#[tokio::test]
async fn the_item_page_and_the_editor_page_lead_to_the_stage_page() {
    let b = Browser::new("store-v12", true).await;
    let own = put(&b, "Own stages", true).to_string();
    let item = b.get(&format!("/items/{T1}")).await;
    let origin = item.select(".item-stages .stage-origin");
    assert!(
        origin
            .text()
            .contains("Started from workflow New user account"),
        "{}",
        origin.text()
    );
    let link = origin.select("a[href]");
    assert_eq!(link.text().as_ref(), "Edit stages");
    assert_eq!(
        link.attr("href").unwrap().as_ref(),
        format!("/items/{T1}/workflow")
    );
    assert!(
        b.get(&format!("/items/{T4}"))
            .await
            .select(".item-stages .stage-origin")
            .text()
            .contains("Started from workflow Simple")
    );
    let item_own = b.get(&format!("/items/{own}")).await;
    let origin = item_own.select(".item-stages .stage-origin p").text();
    assert_eq!(origin.as_ref(), "Own stages");
    // The per-stage forms of the item page are as they were.
    assert_eq!(item.select("[data-stage-row]").length(), 3);
    for stage in ["s20001", "s20002", "s20003"] {
        assert!(
            item.select(&format!("form[action='/items/{T1}/stages/{stage}']"))
                .exists()
        );
    }
    assert_eq!(
        item.select(&format!(
            "form[action='/items/{T1}/stages'] button[value=rename]"
        ))
        .length(),
        3
    );
    assert!(!item.select("form[action$='/workflow']").exists());
    // The editor page: a row with the count and the way in, and "None" for no workflow.
    let editor = b.get(&format!("/items/{T1}/edit")).await;
    // The value of a row of the details, and the text and target of its link.
    type Row = (String, Option<(String, String)>);
    let row = |page: &Document, name: &str| -> Option<Row> {
        page.select(".editor-details .side-row")
            .iter()
            .find(|row| row.select(".side-label").text().as_ref() == name)
            .map(|row| {
                let link = row.select("a");
                let link = link.exists().then(|| {
                    (
                        link.text().to_string(),
                        link.attr("href").unwrap().to_string(),
                    )
                });
                (row.select(".side-value").text().to_string(), link)
            })
    };
    let (count, link) = row(&editor, "Stages").expect("a Stages row");
    assert_eq!(count, "3 stages");
    assert_eq!(
        link,
        Some(("Edit stages".to_owned(), format!("/items/{T1}/workflow")))
    );
    assert_eq!(row(&editor, "Workflow").unwrap().0, "New user account");
    let editor = b.get(&format!("/items/{T5}/edit")).await;
    assert_eq!(row(&editor, "Stages").unwrap().0, "1 stage");
    let editor = b.get(&format!("/items/{own}/edit")).await;
    assert_eq!(row(&editor, "Workflow").unwrap().0, "None");
    assert_eq!(row(&editor, "Stages").unwrap().0, "1 stage");
    let note = b.get(&format!("/items/{N1}/edit")).await;
    assert!(row(&note, "Stages").is_none());
    assert!(
        !b.get(&format!("/items/{N1}"))
            .await
            .select(".item-stages, a[href$='/workflow']")
            .exists()
    );
}

#[tokio::test]
async fn a_todo_can_be_made_with_stages_of_its_own_and_sent_on_to_the_stage_page() {
    let b = Browser::new("store-v12", true).await;
    let new = b.get("/items/new?kind=todo").await;
    // The select keeps its choices and gets one more, the last, which is no slug.
    let options: Vec<(String, String)> = new
        .select("select[name=workflow] option")
        .iter()
        .map(|o| (o.attr("value").unwrap().to_string(), o.text().to_string()))
        .collect();
    assert_eq!(options.first().unwrap().0, "");
    assert!(options.iter().any(|(value, _)| value == "onboarding"));
    assert_eq!(
        options.last().unwrap(),
        &("-".to_owned(), "None, my own stages".to_owned())
    );
    // Two buttons that submit, in this order; the second is the way on to the stages.
    let buttons: Vec<_> = new
        .select("form.item-editor .editor-bar button[type=submit]")
        .iter()
        .map(|button| button.text().to_string())
        .collect();
    assert_eq!(buttons[..2], ["Save", "Create and edit stages"]);
    let then = new.select("button[name=then]");
    assert_eq!(then.attr("value").unwrap().as_ref(), "stages");
    // A note has neither the select nor the second button.
    let note = b.get("/items/new").await;
    assert!(
        !note
            .select("button[name=then], select[name=workflow]")
            .exists()
    );

    let form = |title: &str, kind: &str, workflow: &str, then: Option<&str>| {
        let csrf = new
            .select("input[name=csrf]")
            .attr("value")
            .unwrap()
            .to_string();
        let mut fields = vec![
            ("csrf".to_owned(), csrf),
            ("title".into(), title.into()),
            ("kind".into(), kind.into()),
            ("parent".into(), String::new()),
            ("workflow".into(), workflow.into()),
        ];
        if let Some(then) = then {
            fields.push(("then".into(), then.into()));
        }
        Post {
            action: "/items".into(),
            fields,
        }
    };
    let response = send(&b, &form("Mine", "todo", "-", Some("stages")), 303).await;
    let at = location(&response);
    let id = at
        .strip_prefix("/items/")
        .unwrap()
        .strip_suffix("/workflow")
        .unwrap();
    let made = ops::load_item(&b.store, &item_id(id)).unwrap().0;
    let todo = made.todo.unwrap();
    assert_eq!(todo.workflow, None);
    assert_eq!(todo.stages.len(), 1);
    assert_eq!(todo.stages[0].name, "Done");
    let page = b.get(&at).await;
    assert_eq!(
        page.select("[data-origin]").text().as_ref(),
        "These stages belong to this todo."
    );
    assert!(!page.select("main").text().contains("Started from"));
    // Without `then` the todo is made the same and the redirect is the item's.
    let response = send(&b, &form("Mine too", "todo", "-", None), 303).await;
    let plain = location(&response);
    assert!(!plain.ends_with("/workflow"));
    let made = ops::load_item(&b.store, &item_id(plain.strip_prefix("/items/").unwrap()))
        .unwrap()
        .0;
    assert_eq!(made.todo.unwrap().workflow, None);
    // A workflow of the list keeps its slug, and `then` still goes to the page.
    let response = send(
        &b,
        &form("Ready-made", "todo", "onboarding", Some("stages")),
        303,
    )
    .await;
    let at = location(&response);
    assert!(at.ends_with("/workflow"));
    let page = b.get(&at).await;
    assert!(
        page.select("[data-origin]")
            .text()
            .starts_with("Started from workflow New user account.")
    );
    assert_eq!(
        page.select("li.stage-card").length(),
        4,
        "three stages and the blank card"
    );
    // A note goes to its page, whatever `then` says; the value `-` for a note is refused.
    let response = send(&b, &form("A note", "note", "", Some("stages")), 303).await;
    assert!(!location(&response).ends_with("/workflow"));
    let before = snapshot(&b);
    let page = document(send(&b, &form("Note with stages", "note", "-", None), 422).await).await;
    assert!(
        page.select("main p[role=alert]")
            .text()
            .contains("only a todo has a due date or workflow")
    );
    assert_eq!(snapshot(&b), before);
    // A refused create draws the form again with the choice that was made.
    let long = form(&"界".repeat(201), "todo", "-", Some("stages"));
    let page = document(send(&b, &long, 422).await).await;
    assert_eq!(
        page.select("select[name=workflow] option[selected]")
            .attr("value")
            .unwrap()
            .as_ref(),
        "-"
    );
    assert!(page.select("button[name=then]").exists());
    assert_eq!(snapshot(&b), before);
    // The inline form for a child todo offers the same choice.
    let item = b.get(&format!("/items/{T1}")).await;
    assert_eq!(
        item.select("form[action='/items'] select[name=workflow] option")
            .last()
            .attr("value")
            .unwrap()
            .as_ref(),
        "-"
    );
}

#[tokio::test]
async fn the_stage_page_of_a_todo_made_with_its_own_stages_saves_like_any_other() {
    let b = Browser::new("store-v12", true).await;
    let own = put(&b, "Mine", true).to_string();
    let (page, mut post) = editor(&b, &own, Order::Rendered).await;
    assert_eq!(
        page.select("[data-origin]").text().as_ref(),
        "These stages belong to this todo."
    );
    post.set("stage_name", 0, "Plan");
    post.set("stage_name", 1, "Build");
    let first = values_of(&page, "stage_id")[0].clone();
    post.push("need", &format!("new:{first}"));
    send(&b, &post, 303).await;
    let saved = stages(&b, &own);
    assert_eq!(
        saved.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(),
        ["Plan", "Build"]
    );
    assert_eq!(saved[1].needs, [first]);
    assert_eq!(
        ops::load_item(&b.store, &item_id(&own))
            .unwrap()
            .0
            .todo
            .unwrap()
            .workflow,
        None,
        "a todo with stages of its own still names no workflow"
    );
}

#[tokio::test]
async fn the_workflow_filters_know_no_entry_for_own_stages_and_a_slug_does_not_match_them() {
    let b = Browser::new("store-v12", true).await;
    let values = |page: &Document| -> Vec<String> {
        page.select("input[name=workflow]")
            .iter()
            .map(|c| c.attr("value").unwrap_or_default().to_string())
            .collect()
    };
    let before = values(&b.get("/board").await);
    let own = put(&b, "Mine without a workflow", true).to_string();
    let ready = ops::create_item(
        &b.store,
        &Index::build(&b.store).unwrap(),
        NewItem {
            title: "Mine from a workflow".into(),
            kind: Kind::Todo,
            place: Placement::Last(None),
            workflow: Some("onboarding".into()),
            ..Default::default()
        },
        "fixture-device",
    )
    .unwrap()
    .0
    .to_string();
    // The Board's Workflow filter lists the slugs that todos name, and nothing for a todo that names none.
    let board = b.get("/board").await;
    assert!(
        before.iter().any(|v| v == "onboarding"),
        "the filter lists the slugs that todos name"
    );
    assert_eq!(values(&board), before);
    assert!(!values(&board).iter().any(|v| v == "-"));
    assert!(
        !board
            .select("main")
            .text()
            .to_lowercase()
            .contains("own stages")
    );
    // The Items page lists both todos; a filter on the slug keeps the one that names it only.
    let all = b.get("/items").await;
    let row = |page: &Document, id: &str| page.select(&format!("a[href='/items/{id}']")).exists();
    assert!(row(&all, &own) && row(&all, &ready), "both rows are listed");
    let kept = b.get("/items?workflow=onboarding").await;
    assert!(row(&kept, &ready));
    assert!(!row(&kept, &own), "a filter on a slug does not match it");
    assert!(
        !all.select("main")
            .text()
            .to_lowercase()
            .contains("my own stages")
    );
}

// R156-5: a picture that dag.js leaves without a width is drawn at a floor of its own width, so
// that a label stays 9 px or more and the box scrolls, not the page. The sheet names a layer by
// the x of its first node, so it must agree with `pages::dag` on where a layer starts.
#[test]
fn the_graph_floor_names_every_layer_by_the_x_the_drawing_gives_it() {
    use noted_server::pages::dag::{NODE_W, OFFSET_X, origin};
    let css = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/assets/css/workflows.css"
    ))
    .unwrap();
    // The labels are 12 units and the root font is 15 px (`:root` of base.css).
    for layers in 4..=24_usize {
        let x = origin(layers - 1, 0).0;
        let natural = (x + NODE_W + OFFSET_X) as f64;
        let selector = format!("svg:not([width]):has(> g[transform^=\"translate({x} \"])");
        let rule = css
            .lines()
            .find(|line| line.contains(&selector))
            .unwrap_or_else(|| panic!("no floor for {layers} layers (x = {x})"));
        let rem: f64 = rule
            .split("min-width:")
            .nth(1)
            .and_then(|rest| rest.split("rem").next())
            .and_then(|value| value.trim().parse().ok())
            .unwrap_or_else(|| panic!("no min-width in {rule}"));
        let scale = rem * 15.0 / natural;
        assert!(
            (0.75..=1.0).contains(&scale),
            "{layers} layers: the floor draws it at scale {scale:.2}, a label of {:.1} px",
            12.0 * scale
        );
    }
}

/// The declarations of the first rule that starts with `selector` inside the block that starts
/// with `media` (the sheet keeps one rule to a line).
fn rule_in(css: &str, media: &str, selector: &str) -> Option<String> {
    let mut depth = 0_usize;
    let mut block = String::new();
    for line in css.lines() {
        let line = line.trim();
        if depth == 0 && line.starts_with("@media") {
            block = line.to_owned();
        }
        if block.starts_with(media)
            && line.starts_with(selector)
            && let Some((_, rest)) = line.split_once('{')
        {
            return Some(rest.trim_end_matches('}').trim().to_owned());
        }
        depth += line.matches('{').count();
        depth = depth.saturating_sub(line.matches('}').count());
        if depth == 0 {
            block.clear();
        }
    }
    None
}

// R156-9 and the cards of a long todo: the look of the stage page is scoped by the class of its
// form, so that the Workflows page, which shares the cards, is drawn as before.
#[tokio::test]
async fn the_short_cards_and_the_save_row_belong_to_the_stage_page_only() {
    let b = Browser::new("store-v12", true).await;
    let page = b.get(&format!("/items/{T1}/workflow")).await;
    assert!(page.select("form.stage-edit[data-draft]").exists());
    let workflows = b.get("/workflows/onboarding").await;
    assert!(workflows.select("form.workflow-editor").exists());
    assert!(
        !workflows.select(".stage-edit").exists(),
        "the Workflows page does not wear the class"
    );

    // Save stays the last submit of the form, after every button of the cards.
    let submits: Vec<String> = page
        .select("form.stage-edit button[type=submit], form.stage-edit button:not([type])")
        .iter()
        .map(|b| b.text().trim().to_owned())
        .collect();
    assert_eq!(
        submits.last().map(String::as_str),
        Some("Save stages"),
        "{submits:?}"
    );

    let css = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/assets/css/workflows.css"
    ))
    .unwrap();
    let desktop = "@media (min-width: 900px)";
    let has = |selector: &str, declarations: &[&str]| {
        let rule = rule_in(&css, desktop, selector)
            .unwrap_or_else(|| panic!("no rule {selector} from 900 px"));
        for wanted in declarations {
            assert!(
                rule.contains(wanted),
                "{selector}: {wanted} is not in {rule}"
            );
        }
    };
    has(
        ".stage-edit > .button-row",
        &[
            "position: sticky",
            "inset-block-end: calc(-1 * var(--s5))",
            "background: var(--bg)",
        ],
    );
    // The control that has the focus is scrolled to above the row: the height of the row (a
    // control, two paddings and the border) and a gap are kept free at the foot of main.
    has(
        "main:has(.stage-edit)",
        &["scroll-padding-block-end: calc(var(--control-h) + 2 * var(--s3) + 1px + var(--s2))"],
    );
    has(
        ".stage-edit .stage-needs {",
        &["max-height", "overflow-y: auto"],
    );
    has(
        ".stage-edit .stage-needs label {",
        &["white-space: nowrap", "text-overflow: ellipsis"],
    );
    has(
        ".stage-edit .stage-needs label:has(input:checked)",
        &["order: -1", "white-space: normal"],
    );
    // A box that a refusal asks for is scrolled into view above the row, not under it.
    has(".stage-drop { scroll-margin-block-end", &["6rem"]);
    // Tab shows the whole pill that has the focus, not only its box.
    has(".stage-edit .stage-needs input", &["scroll-margin-block"]);
    // The row is as wide as the stages column wherever there are two columns.
    for (media, gap) in [
        ("@media (min-width: 1280px)", "--s4"),
        ("@media (min-width: 1920px)", "--s5"),
    ] {
        has_in(&css, media, ".stage-edit > .button-row", gap);
    }
}

fn has_in(css: &str, media: &str, selector: &str, wanted: &str) {
    let rule = rule_in(css, media, selector).unwrap_or_else(|| panic!("no {selector} in {media}"));
    assert!(rule.contains(wanted), "{selector} in {media}: {rule}");
}
