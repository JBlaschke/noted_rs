//! Repositories on the item page through the public router (WP-178, M12): the Add and Edit
//! pop-overs, the card, Delete, a refused save, a stored value that fails its check, and the
//! promise that no route writes a pin. Every request goes through `tower::oneshot`; no `git`
//! runs and no address is contacted (the addresses are `example.org` and `.invalid`).
#[allow(dead_code)] // the shared browser has more helpers than this binary uses
#[path = "dashboard_forms/by_fixture.rs"]
mod by_fixture;

use by_fixture::{Browser, Form, document};
use dom_query::{Document, Selection};
use noted_core::ops::{self, NewRepository, PinChange};
use noted_core::repository::{RepoInput, check_address, check_ref};
use noted_core::{DocPath, Expect, Hash, Item, ItemId, Store};
use std::fs;

/// "Onboard new user: A. Lovelace" of `store-v12`: a todo with one link, `ref001`.
const ITEM: &str = "01M8RQKSEG0000000000000002";
const ADDRESS: &str = "https://example.org/team/plan.git";
const PIN: &str = "4f0b6a5c1d2e3f405162738495a6b7c8d9e0f1a2";
const OTHER_PIN: &str = "0123456789abcdef0123456789abcdef01234567";
const CLONES: &str = "Clones are made on a device with noted; this page cannot see them.";

fn item_id() -> ItemId {
    ITEM.parse().unwrap()
}

fn load(b: &Browser) -> (Item, Hash) {
    ops::load_item(&b.store, &item_id()).unwrap()
}

fn files(b: &Browser) -> Vec<Vec<u8>> {
    let id = item_id();
    [
        DocPath::item(&id).to_string(),
        DocPath::events(&id).to_string(),
        "noted.toml".to_owned(),
    ]
    .iter()
    .map(|path| fs::read(b.store.dir().join(path)).unwrap_or_default())
    .collect()
}

fn item_path(b: &Browser) -> std::path::PathBuf {
    b.store.dir().join(DocPath::item(&item_id()).to_string())
}

/// Adds a repository with the op, as a person with the CLI would, and returns its resource id.
fn make_in(store: &Store, address: &str, git_ref: Option<&str>, title: Option<&str>) -> String {
    let (_, hash) = ops::load_item(store, &item_id()).unwrap();
    let new = NewRepository {
        input: RepoInput {
            address: address.into(),
            git_ref: git_ref.map(Into::into),
        },
        title: title.map(Into::into),
        note: None,
    };
    ops::add_repository(store, &item_id(), new, Expect::Hash(hash), "fixture")
        .unwrap()
        .0
}

fn make(b: &Browser, address: &str, git_ref: Option<&str>, title: Option<&str>) -> String {
    make_in(&b.store, address, git_ref, title)
}

fn make_with_note(b: &Browser, address: &str, title: &str, note: &str) -> String {
    let (_, hash) = load(b);
    let new = NewRepository {
        input: RepoInput {
            address: address.into(),
            git_ref: None,
        },
        title: Some(title.into()),
        note: Some(note.into()),
    };
    ops::add_repository(&b.store, &item_id(), new, Expect::Hash(hash), "fixture")
        .unwrap()
        .0
}

fn pin_in(store: &Store, rid: &str, pin: &str) {
    let (item, hash) = ops::load_item(store, &item_id()).unwrap();
    let r = item.resource(rid).unwrap();
    let change = PinChange {
        address: r.git.clone().unwrap(),
        git_ref: r.git_ref.clone(),
        pin: Some(pin.into()),
    };
    ops::pin_repository(
        store,
        &item_id(),
        rid,
        change,
        Expect::Hash(hash),
        "fixture",
    )
    .unwrap();
}

fn pin(b: &Browser, rid: &str, pin: &str) {
    pin_in(&b.store, rid, pin);
}

fn stored(b: &Browser, rid: &str) -> noted_core::Resource {
    load(b).0.resource(rid).unwrap().clone()
}

async fn page(b: &Browser) -> Document {
    b.get(&format!("/items/{ITEM}")).await
}

fn card<'a>(page: &'a Document, rid: &str) -> Selection<'a> {
    let card = page.select(&format!("li.resource[data-repo=\"{rid}\"]"));
    assert_eq!(card.length(), 1, "the card of {rid}");
    assert_eq!(
        card.attr("id").as_deref(),
        Some(format!("resource-{rid}").as_str())
    );
    card
}

fn add_form(page: &Document) -> Form {
    Form::read(page, "form[action$='/repositories'] button")
}

fn edit_form(page: &Document, rid: &str) -> Form {
    Form::read(page, &format!("form[action$='/repositories/{rid}'] button"))
}

fn text(selection: &Selection<'_>) -> String {
    selection.text().trim().to_owned()
}

#[tokio::test]
async fn add_pop_over_is_beside_add_link_and_attach_file_with_the_item_hash() {
    let b = Browser::new("store-v12", false).await;
    let (_, hash) = load(&b);
    let doc = page(&b).await;
    let add = doc.select("div.resource-add");
    let labels: Vec<String> = add
        .select("details[data-pop] > summary")
        .iter()
        .map(|s| text(&s))
        .collect();
    assert_eq!(labels, ["Add link", "Attach file", "Add repository"]);
    let pop = doc.select("details[data-pop]:has(form[action$='/repositories'])");
    assert_eq!(pop.length(), 1);
    assert_eq!(pop.attr("open"), None, "closed until it is asked for");
    let form = pop.select("form");
    assert_eq!(
        form.attr("action").as_deref(),
        Some(format!("/items/{ITEM}/repositories").as_str())
    );
    assert_eq!(form.attr("method").as_deref(), Some("post"));
    assert_eq!(
        form.select("input[name=hash]").attr("value").as_deref(),
        Some(hash.to_string().as_str())
    );
    for name in ["address", "branch", "title"] {
        assert_eq!(form.select(&format!("input[name={name}]")).length(), 1);
    }
    assert!(
        form.select("input[name=address]")
            .attr("required")
            .is_some(),
        "the address is required"
    );
    assert_eq!(form.select("textarea[name=note]").length(), 1);
    assert!(!form.select("[name=git_pin], [name=pin]").exists());
    let said = form.text();
    assert!(said.contains("Do not put a password or a token in the address"));
    assert!(said.contains("an http address is not encrypted: use https if the host has it"));
    assert_eq!(form.select("a[data-cancel]").length(), 1);
    assert!(
        !doc.select("li.resource[data-repo]").exists(),
        "no card without a repository"
    );
}

#[tokio::test]
async fn the_add_pop_over_creates_a_card_with_both_commands_character_for_character() {
    let b = Browser::new("store-v12", false).await;
    let before = load(&b).0.resources.len();
    let mut form = add_form(&page(&b).await);
    form.set("address", &format!("  {ADDRESS}  "));
    form.set("branch", "main");
    form.set("title", "The plan");
    form.set("note", "Read *this* first <script>alert(1)</script>");
    let response = b.submit(&form, 303).await;
    let (item, _) = load(&b);
    assert_eq!(item.resources.len(), before + 1);
    let r = item.resources.last().unwrap().clone();
    assert_eq!(
        response.headers()["location"],
        format!("/items/{ITEM}#resource-{}", r.id)
    );
    assert_eq!(r.git.as_deref(), Some(ADDRESS), "the ends are trimmed");
    assert_eq!(r.git_ref.as_deref(), Some("main"));
    assert_eq!(r.git_pin, None, "adding writes no pin");
    assert_eq!(r.title.as_deref(), Some("The plan"));
    assert_eq!(r.url, "");
    assert!(r.file.is_none() && r.archive.is_none());
    let toml = fs::read_to_string(b.store.dir().join("noted.toml")).unwrap();
    assert!(
        toml.contains("schema = 3"),
        "the first repository raises the store: {toml}"
    );

    let doc = page(&b).await;
    let card = card(&doc, &r.id);
    assert_eq!(text(&card.select(".resource-kind")), "Repository");
    assert_eq!(text(&card.select(".resource-name")), "The plan");
    let said = card.text();
    assert!(said.contains(ADDRESS), "the address is shown as text");
    assert!(said.contains("branch main"));
    assert!(!said.contains("default branch"));
    let pin = card.select("[data-pin]");
    assert_eq!(pin.length(), 1);
    assert_eq!(text(&pin), "not pinned yet");
    assert_eq!(pin.attr("title"), None);

    let noted = card.select("code[data-clone=\"noted\"]");
    assert_eq!(noted.length(), 1);
    assert_eq!(
        noted.text().as_ref(),
        format!("noted repo clone '{ITEM}' '{}'", r.id)
    );
    let git = card.select("details code[data-clone=\"git\"]");
    assert_eq!(git.length(), 1);
    assert_eq!(
        git.text().as_ref(),
        "git clone --branch='main' -- 'https://example.org/team/plan.git' 'plan'"
    );
    let repo = r.repository().unwrap();
    assert_eq!(
        noted.text().as_ref(),
        repo.clone_command(&item_id(), &r.id).unwrap()
    );
    assert_eq!(git.text().as_ref(), repo.git_command().unwrap());
    assert_eq!(
        text(&card.select("details:has(code[data-clone=\"git\"]) > summary")),
        "Without noted"
    );
    assert!(
        !card
            .select("details:has(code[data-clone=\"git\"])")
            .is("[open]")
    );

    for which in ["noted", "git"] {
        let copy = card.select(&format!("button[data-copy=\"{which}\"]"));
        assert_eq!(copy.length(), 1, "{which}");
        assert_eq!(copy.attr("type").as_deref(), Some("button"));
        assert!(
            copy.attr("hidden").is_some(),
            "a script shows Copy; without one it is not drawn"
        );
    }
    assert!(card.text().contains(CLONES));
    assert!(
        !card.select("a:not([data-cancel])").exists(),
        "no Open, no Note link, no link: only the Cancel of a pop-over"
    );
    for cancel in card.select("a[data-cancel]").iter() {
        assert!(
            cancel
                .attr("href")
                .unwrap()
                .starts_with(&format!("/items/{ITEM}")),
            "Cancel goes back to the item"
        );
    }
    assert!(!card.select("form[action$='/archive']").exists());
    assert!(!card.select("[download]").exists());
    assert!(
        !card
            .select("[href]")
            .iter()
            .any(|e| e.attr("href").unwrap().contains("example.org")),
        "the address is never an href"
    );
    assert!(!card.select("form[action$='/files']").exists());
    let actions: Vec<String> = card
        .select("[data-resource-actions] > details > summary")
        .iter()
        .map(|s| text(&s))
        .collect();
    assert_eq!(actions, ["Edit", "Delete"]);
    assert_eq!(card.select("em").text().as_ref(), "this");
    assert!(
        !doc.select("script:not([src])").exists() && !card.select("script").exists(),
        "a note is sanitized"
    );
    // The new card is the only one added to the Resources section.
    assert_eq!(doc.select("li.resource").length(), before + 1);
}

#[tokio::test]
async fn a_card_without_a_title_shows_the_host_and_the_path_and_a_default_branch() {
    let b = Browser::new("store-v12", false).await;
    let github = make(&b, "owner/repo", None, None);
    let scp = make(&b, "git@example.org:team/tools.git", None, None);
    let http = make(&b, "http://example.org/team/old.git", Some("v1.2"), None);
    let port = make(&b, "https://example.org:8443/team/x.git", None, None);
    let doc = page(&b).await;
    assert_eq!(
        text(&card(&doc, &port).select(".resource-name")),
        "example.org/team/x.git",
        "the port is not part of the name"
    );
    assert_eq!(
        text(&card(&doc, &github).select(".resource-name")),
        "github.com/owner/repo.git"
    );
    assert_eq!(
        text(&card(&doc, &scp).select(".resource-name")),
        "example.org/team/tools.git"
    );
    assert!(card(&doc, &github).text().contains("default branch"));
    let http_card = card(&doc, &http);
    assert_eq!(
        text(&http_card.select(".resource-name")),
        "example.org/team/old.git"
    );
    assert!(
        http_card
            .text()
            .contains(noted_core::repository::HTTP_NOTICE),
        "an http address says that it is not encrypted"
    );
    assert!(
        !card(&doc, &github)
            .text()
            .contains(noted_core::repository::HTTP_NOTICE)
    );
    assert!(http_card.text().contains("branch v1.2"));
}

#[tokio::test]
async fn a_pinned_card_shows_seven_characters_with_the_whole_id_in_the_title() {
    let b = Browser::new("store-v12", false).await;
    let rid = make(&b, ADDRESS, None, Some("Plan"));
    pin(&b, &rid, PIN);
    let doc = page(&b).await;
    let card = card(&doc, &rid);
    let pinned = card.select("[data-pin]");
    assert_eq!(text(&pinned), "pinned 4f0b6a5");
    assert_eq!(pinned.attr("title").as_deref(), Some(PIN));
    assert_eq!(
        card.select("code[data-clone=\"git\"]").text().as_ref(),
        format!(
            "git clone -- '{ADDRESS}' 'plan' && git -C 'plan' switch --detach -- '{PIN}^{{commit}}'"
        )
    );
    assert_eq!(
        card.select("code[data-clone=\"noted\"]").text().as_ref(),
        format!("noted repo clone '{ITEM}' '{rid}'")
    );
}

#[tokio::test]
async fn the_edit_pop_over_posts_to_its_route_and_only_a_moved_address_or_branch_drops_the_pin() {
    let b = Browser::new("store-v12", false).await;
    let rid = make(&b, ADDRESS, Some("main"), Some("Plan"));
    pin(&b, &rid, PIN);

    let doc = page(&b).await;
    let pop = doc.select(&format!(
        "details[data-pop]:has(form[action$='/repositories/{rid}'])"
    ));
    assert_eq!(text(&pop.select("summary")), "Edit");
    assert_eq!(pop.attr("open"), None);
    let mut form = edit_form(&doc, &rid);
    assert_eq!(
        form.action,
        format!("/items/{ITEM}/repositories/{rid}"),
        "Edit has a route of its own, not the link's"
    );
    assert_eq!(form.values["address"], ADDRESS);
    assert_eq!(form.values["branch"], "main");
    assert_eq!(form.values["title"], "Plan");
    assert!(
        pop.text()
            .contains("Changing the address or the branch removes the pin.")
    );

    // A title and a note keep the pin.
    form.set("title", "The plan");
    form.set("note", "A note");
    b.submit(&form, 303).await;
    let r = stored(&b, &rid);
    assert_eq!(r.title.as_deref(), Some("The plan"));
    assert_eq!(r.note.as_deref(), Some("A note"));
    assert_eq!(r.git_pin.as_deref(), Some(PIN));

    // The same values again write nothing.
    let doc = page(&b).await;
    let mut same = edit_form(&doc, &rid);
    let written = files(&b);
    let response = b.submit(&same, 303).await;
    assert_eq!(
        response.headers()["location"],
        format!("/items/{ITEM}#resource-{rid}")
    );
    assert_eq!(files(&b), written, "nothing changed, nothing is written");

    // A new branch drops it.
    same.set("branch", "next");
    b.submit(&same, 303).await;
    let r = stored(&b, &rid);
    assert_eq!(r.git_ref.as_deref(), Some("next"));
    assert_eq!(r.git_pin, None, "the branch moved: the pin is dropped");
    pin(&b, &rid, PIN);

    // A new address drops it, and the card says so.
    let doc = page(&b).await;
    assert_eq!(
        text(&card(&doc, &rid).select("[data-pin]")),
        "pinned 4f0b6a5"
    );
    let mut moved = edit_form(&doc, &rid);
    moved.set("address", "https://example.org/team/other.git");
    moved.set("branch", "");
    b.submit(&moved, 303).await;
    let r = stored(&b, &rid);
    assert_eq!(r.git.as_deref(), Some("https://example.org/team/other.git"));
    assert_eq!(r.git_ref, None);
    assert_eq!(r.git_pin, None);
    let doc = page(&b).await;
    assert_eq!(
        text(&card(&doc, &rid).select("[data-pin]")),
        "not pinned yet"
    );
    assert!(card(&doc, &rid).text().contains("default branch"));
}

#[tokio::test]
async fn delete_is_the_existing_route_and_its_confirmation_says_that_a_clone_stays() {
    let b = Browser::new("store-v12", false).await;
    let rid = make(&b, ADDRESS, None, Some("Plan"));
    let doc = page(&b).await;
    let pop = doc.select(&format!(
        "details[data-pop]:has(form[action$='/resources/{rid}/delete'])"
    ));
    assert_eq!(text(&pop.select("summary")), "Delete");
    assert_eq!(pop.attr("open"), None);
    assert!(
        pop.text()
            .contains("Remove this repository from the item? A clone on a device stays there.")
    );
    assert!(!pop.text().contains("Remove this link?"));
    let form = Form::read(
        &doc,
        &format!("form[action$='/resources/{rid}/delete'] button"),
    );
    assert_eq!(form.action, format!("/items/{ITEM}/resources/{rid}/delete"));
    assert!(form.values.contains_key("hash"));
    let response = b.submit(&form, 303).await;
    assert_eq!(
        response.headers()["location"],
        format!("/items/{ITEM}#resources")
    );
    assert!(load(&b).0.resource(&rid).is_none());
    assert!(!page(&b).await.select("li.resource[data-repo]").exists());
}

#[tokio::test]
async fn a_stale_add_is_409_and_keeps_the_typed_text_in_the_open_pop_over() {
    let b = Browser::new("store-v12", false).await;
    let mut form = add_form(&page(&b).await);
    // Someone else changes the item after the page was drawn.
    let other = make(&b, "https://example.org/team/elsewhere.git", None, None);
    let (_, current) = load(&b);
    let written = files(&b);
    form.set("address", "https://example.org/team/typed.git#dev");
    form.set("title", "Typed title");
    form.set("note", "Typed note");
    let doc = document(b.submit(&form, 409).await).await;
    assert_eq!(files(&b), written, "a stale save writes nothing");
    let pop = doc.select("details[data-pop][open]:has(form[action$='/repositories'])");
    assert_eq!(pop.length(), 1, "the pop-over is open");
    let again = pop.select("form");
    assert!(again.attr("data-unsaved").is_some());
    assert_eq!(
        again.select("input[name=address]").attr("value").as_deref(),
        Some("https://example.org/team/typed.git#dev")
    );
    assert_eq!(
        again.select("input[name=title]").attr("value").as_deref(),
        Some("Typed title")
    );
    assert_eq!(text(&again.select("textarea[name=note]")), "Typed note");
    assert_eq!(
        again.select("input[name=hash]").attr("value").as_deref(),
        Some(current.to_string().as_str()),
        "Save now applies to what the page shows"
    );
    assert!(
        again
            .select("[role=alert]")
            .text()
            .contains("The item changed since the page was loaded")
    );
    assert!(
        doc.select(&format!("li.resource[data-repo=\"{other}\"]"))
            .exists()
    );

    // Sent again with the current version, it is written, `#dev` as the branch.
    let retry = add_form(&doc);
    b.submit(&retry, 303).await;
    let (item, _) = load(&b);
    let r = item.resources.last().unwrap();
    assert_eq!(r.git.as_deref(), Some("https://example.org/team/typed.git"));
    assert_eq!(r.git_ref.as_deref(), Some("dev"));
}

#[tokio::test]
async fn a_stale_edit_is_409_keeps_the_typed_text_and_applies_to_the_current_version() {
    let b = Browser::new("store-v12", false).await;
    let rid = make(&b, ADDRESS, None, Some("Plan"));
    let mut form = edit_form(&page(&b).await, &rid);
    make(&b, "owner/repo", None, None);
    let written = files(&b);
    form.set("title", "Typed title");
    form.set("note", "Typed note");
    let doc = document(b.submit(&form, 409).await).await;
    assert_eq!(files(&b), written);
    let pop = doc.select(&format!(
        "details[data-pop][open]:has(form[action$='/repositories/{rid}'])"
    ));
    assert_eq!(pop.length(), 1);
    let again = pop.select("form");
    assert!(again.attr("data-unsaved").is_some());
    assert_eq!(
        again.select("input[name=title]").attr("value").as_deref(),
        Some("Typed title")
    );
    assert_eq!(text(&again.select("textarea[name=note]")), "Typed note");
    assert_eq!(text(&again.select("button")), "Apply to current version");
    assert_eq!(
        doc.select("details[data-pop][open]").length(),
        1,
        "only the refused pop-over is open"
    );
    b.submit(&edit_form(&doc, &rid), 303).await;
    let r = stored(&b, &rid);
    assert_eq!(r.title.as_deref(), Some("Typed title"));
    assert_eq!(r.note.as_deref(), Some("Typed note"));
}

#[tokio::test]
async fn a_bad_address_is_422_with_the_sentence_of_the_check_and_writes_nothing() {
    let b = Browser::new("store-v12", false).await;
    let written = files(&b);
    let (_, hash) = load(&b);
    for bad in [
        "ftp://example.org/team/plan.git",
        "-oProxyCommand=true",
        "ext::sh -c true",
        "https://user:FAKEtoken@example.org/team/plan.git",
        "file:///etc/passwd",
        "",
    ] {
        let mut form = add_form(&page(&b).await);
        form.set("address", bad);
        form.set("title", "Typed title");
        let doc = document(b.submit(&form, 422).await).await;
        assert_eq!(files(&b), written, "{bad:?} writes nothing");
        let pop = doc.select("details[data-pop][open]:has(form[action$='/repositories'])");
        assert_eq!(pop.length(), 1, "{bad:?}");
        let again = pop.select("form");
        assert!(again.attr("data-unsaved").is_some());
        assert_eq!(
            again.select("input[name=address]").attr("value").as_deref(),
            Some(bad),
            "the typed address is kept as typed"
        );
        assert_eq!(
            again.select("input[name=title]").attr("value").as_deref(),
            Some("Typed title")
        );
        assert_eq!(
            again.select("input[name=hash]").attr("value").as_deref(),
            Some(hash.to_string().as_str()),
            "a 422 keeps the version the form was posted with"
        );
        if !bad.is_empty() {
            let sentence = check_address(bad).unwrap_err().to_string();
            assert!(
                text(&again.select("[role=alert]")).contains(&format!("Address: {sentence}")),
                "{bad:?}: the sentence stands after the name of its field: {}",
                text(&again.select("[role=alert]"))
            );
        }
        assert!(!doc.select("li.resource[data-repo]").exists());
    }
}

#[tokio::test]
async fn a_bad_branch_is_422_and_a_bad_edit_keeps_what_was_stored() {
    let b = Browser::new("store-v12", false).await;
    let mut form = add_form(&page(&b).await);
    form.set("address", ADDRESS);
    form.set("branch", "--upload-pack=x");
    let written = files(&b);
    let doc = document(b.submit(&form, 422).await).await;
    assert_eq!(files(&b), written);
    let said = text(&doc.select("details[data-pop][open] [role=alert]"));
    let sentence = check_ref("--upload-pack=x").unwrap_err().to_string();
    assert!(
        said.contains(&format!("Branch or tag: {sentence}")),
        "the sentence stands after the name of its field: {said}"
    );

    let rid = make(&b, ADDRESS, Some("main"), Some("Plan"));
    let mut form = edit_form(&page(&b).await, &rid);
    let written = files(&b);
    form.set("address", "javascript:alert(1)");
    let doc = document(b.submit(&form, 422).await).await;
    assert_eq!(files(&b), written);
    let sentence = check_address("javascript:alert(1)")
        .unwrap_err()
        .to_string();
    assert!(
        text(&doc.select("details[data-pop][open] [role=alert]"))
            .contains(&format!("Address: {sentence}"))
    );
    assert_eq!(
        doc.select(&format!(
            "details[data-pop][open]:has(form[action$='/repositories/{rid}'])"
        ))
        .length(),
        1
    );
    assert_eq!(stored(&b, &rid).git.as_deref(), Some(ADDRESS));
}

#[tokio::test]
async fn a_branch_after_the_hash_sign_and_a_different_filled_branch_is_422() {
    let b = Browser::new("store-v12", false).await;
    let written = files(&b);
    let mut form = add_form(&page(&b).await);
    form.set("address", &format!("{ADDRESS}#main"));
    form.set("branch", "dev");
    let doc = document(b.submit(&form, 422).await).await;
    assert_eq!(files(&b), written, "two branches: nothing is written");
    assert!(
        text(&doc.select("details[data-pop][open] [role=alert]")).contains("two branches given")
    );
    assert_eq!(
        doc.select("details[data-pop][open] input[name=address]")
            .attr("value")
            .as_deref(),
        Some(format!("{ADDRESS}#main").as_str())
    );
    assert_eq!(
        doc.select("details[data-pop][open] input[name=branch]")
            .attr("value")
            .as_deref(),
        Some("dev")
    );

    // The same branch twice is one branch; `#main` alone is the branch; an empty one is none.
    for (branch, expected) in [("main", "main"), ("", "main")] {
        let mut form = add_form(&page(&b).await);
        form.set("address", &format!("{ADDRESS}#main"));
        form.set("branch", branch);
        b.submit(&form, 303).await;
        let (item, _) = load(&b);
        let r = item.resources.last().unwrap();
        assert_eq!(r.git.as_deref(), Some(ADDRESS), "the `#` is not stored");
        assert_eq!(r.git_ref.as_deref(), Some(expected));
    }

    // Edit takes the same rule.
    let rid = make(&b, ADDRESS, None, None);
    let mut form = edit_form(&page(&b).await, &rid);
    form.set("address", &format!("{ADDRESS}#main"));
    form.set("branch", "dev");
    let doc = document(b.submit(&form, 422).await).await;
    assert!(
        text(&doc.select("details[data-pop][open] [role=alert]")).contains("two branches given")
    );
    assert_eq!(stored(&b, &rid).git_ref, None);
}

#[tokio::test]
async fn a_stored_address_that_fails_its_check_is_text_with_no_command_and_no_copy() {
    let b = Browser::new("store-v12", false).await;
    let rid = make(&b, ADDRESS, None, Some("Plan"));
    let bad = "ext::sh -c touch${IFS}x\"><img src=x onerror=alert(1)>";
    // A hand edit, as a merge or a text editor could leave it.
    let path = item_path(&b);
    let bytes = fs::read_to_string(&path).unwrap();
    let toml_bad = bad.replace('\\', "\\\\").replace('"', "\\\"");
    let edited = bytes.replace(
        &format!("git = \"{ADDRESS}\""),
        &format!("git = \"{toml_bad}\""),
    );
    assert_ne!(bytes, edited, "the hand edit landed");
    fs::write(&path, &edited).unwrap();
    assert_eq!(stored(&b, &rid).git.as_deref(), Some(bad));

    let doc = page(&b).await;
    let card = card(&doc, &rid);
    assert!(card.text().contains(bad), "the value is shown, as text");
    assert!(card.text().contains("this address fails its check: "));
    let reason = text(&card.select(".repo-refused"));
    let expected = check_address(bad).unwrap_err().to_string();
    assert_eq!(reason, format!("this address fails its check: {expected}"));
    assert!(
        !card.select("[data-clone]").exists(),
        "no command from a bad value"
    );
    assert!(!card.select("[data-copy]").exists());
    assert!(!card.select("details code").exists());
    assert!(!card.select("a:not([data-cancel]), img, script").exists());
    assert!(
        !card.select("[src], [onerror]").exists(),
        "the address is never an attribute"
    );
    assert!(
        !card
            .select("[href]")
            .iter()
            .any(|e| e.attr("href").unwrap().contains("touch")),
        "the address is never an href"
    );
    assert!(card.text().contains(CLONES));
    let actions: Vec<String> = card
        .select("[data-resource-actions] > details > summary")
        .iter()
        .map(|s| text(&s))
        .collect();
    assert_eq!(actions, ["Edit", "Delete"], "Edit and Delete as usual");
    assert_eq!(
        card.select("[data-resource-actions] input[name=address]")
            .attr("value")
            .as_deref(),
        Some(bad),
        "the Edit form holds the value as stored"
    );

    // A title edit writes the stored address back byte for byte.
    let mut form = edit_form(&doc, &rid);
    form.set("title", "Still the plan");
    b.submit(&form, 303).await;
    let r = stored(&b, &rid);
    assert_eq!(r.git.as_deref(), Some(bad));
    assert_eq!(r.title.as_deref(), Some("Still the plan"));
    // And Delete works.
    let doc = page(&b).await;
    let delete = Form::read(
        &doc,
        &format!("form[action$='/resources/{rid}/delete'] button"),
    );
    b.submit(&delete, 303).await;
    assert!(load(&b).0.resource(&rid).is_none());
}

#[tokio::test]
async fn a_title_edit_writes_back_a_stored_address_with_a_hash_sign_unsplit() {
    let b = Browser::new("store-v12", false).await;
    let rid = make(&b, ADDRESS, Some("main"), Some("Plan"));
    pin(&b, &rid, PIN);
    // A hand edit: `check_address` refuses a `#`, and the form would split at it.
    let hand = format!("{ADDRESS}#x");
    let path = item_path(&b);
    let bytes = fs::read_to_string(&path).unwrap();
    let edited = bytes.replace(
        &format!("git = \"{ADDRESS}\""),
        &format!("git = \"{hand}\""),
    );
    assert_ne!(bytes, edited, "the hand edit landed");
    fs::write(&path, &edited).unwrap();
    let r = stored(&b, &rid);
    assert_eq!(r.git.as_deref(), Some(hand.as_str()));
    assert_eq!(r.git_ref.as_deref(), Some("main"));
    assert_eq!(r.git_pin.as_deref(), Some(PIN));

    let doc = page(&b).await;
    assert!(
        !card(&doc, &rid)
            .select("[data-clone], [data-copy]")
            .exists(),
        "a value that fails its check gives no command"
    );
    let mut form = edit_form(&doc, &rid);
    assert_eq!(
        form.values["address"], hand,
        "the form holds the stored value"
    );
    assert_eq!(form.values["branch"], "main");
    form.set("title", "Still the plan");
    b.submit(&form, 303).await;

    let r = stored(&b, &rid);
    assert_eq!(r.title.as_deref(), Some("Still the plan"));
    assert_eq!(
        r.git.as_deref(),
        Some(hand.as_str()),
        "not split at the `#`"
    );
    assert_eq!(r.git_ref.as_deref(), Some("main"));
    assert_eq!(r.git_pin.as_deref(), Some(PIN), "the pin is not dropped");
    let after = fs::read_to_string(&path).unwrap();
    for line in [
        format!("git = \"{hand}\""),
        "git_ref = \"main\"".to_owned(),
        format!("git_pin = \"{PIN}\""),
    ] {
        assert!(after.contains(&line), "{line} is still in the file");
    }
}

#[tokio::test]
async fn a_note_with_a_nul_and_a_backslash_survives_an_edit_of_the_title() {
    let b = Browser::new("store-v12", false).await;
    let note = "a\0b\\c";
    let rid = make_with_note(&b, ADDRESS, "Plan", note);
    assert_eq!(stored(&b, &rid).note.as_deref(), Some(note));

    let doc = page(&b).await;
    let mut form = edit_form(&doc, &rid);
    assert_eq!(
        form.values["note"], r"a\0b\\c",
        "the note is drawn with \\0 and \\\\"
    );
    assert_eq!(
        form.values.get("escaped_text").map(String::as_str),
        Some("true"),
        "and the form says so"
    );
    assert!(
        doc.select(&format!(
            "details[data-pop]:has(form[action$='/repositories/{rid}'])"
        ))
        .text()
        .contains(r"Use \0 for NUL and \\ for a backslash in the note.")
    );

    form.set("title", "Retitled");
    b.submit(&form, 303).await;
    let r = stored(&b, &rid);
    assert_eq!(r.title.as_deref(), Some("Retitled"));
    assert_eq!(
        r.note.as_deref(),
        Some(note),
        "what the form holds is read back as it was stored"
    );
}

#[tokio::test]
async fn a_stored_bad_branch_or_pin_gives_no_command_either() {
    let b = Browser::new("store-v12", false).await;
    let by_ref = make(&b, ADDRESS, Some("main"), None);
    let by_pin = make(&b, "owner/repo", None, None);
    pin(&b, &by_pin, PIN);
    let path = item_path(&b);
    let bytes = fs::read_to_string(&path).unwrap();
    let edited = bytes
        .replace("git_ref = \"main\"", "git_ref = \"--upload-pack=x\"")
        .replace(PIN, "not a commit");
    assert_ne!(bytes, edited);
    fs::write(&path, edited).unwrap();
    let doc = page(&b).await;
    for rid in [&by_ref, &by_pin] {
        let card = card(&doc, rid);
        assert!(!card.select("[data-clone], [data-copy]").exists(), "{rid}");
        assert!(
            card.text().contains("this address fails its check: "),
            "{rid}"
        );
    }
}

#[tokio::test]
async fn no_route_writes_a_pin() {
    let b = Browser::new("store-v12", false).await;
    // Add: a `git_pin` field is not read.
    let mut form = add_form(&page(&b).await);
    form.values.insert("git_pin".into(), PIN.into());
    form.values.insert("pin".into(), PIN.into());
    form.set("address", ADDRESS);
    b.submit(&form, 303).await;
    let (item, _) = load(&b);
    let rid = item.resources.last().unwrap().id.clone();
    assert_eq!(stored(&b, &rid).git_pin, None, "Add writes no pin");

    // Edit with nothing else changed: the post changes nothing.
    let before = files(&b);
    let mut form = edit_form(&page(&b).await, &rid);
    form.values.insert("git_pin".into(), PIN.into());
    b.submit(&form, 303).await;
    assert_eq!(
        files(&b),
        before,
        "a post with a git_pin field changes nothing"
    );
    assert_eq!(stored(&b, &rid).git_pin, None);

    // Edit of a pinned one with another pin: the stored pin is left alone.
    pin(&b, &rid, PIN);
    let mut form = edit_form(&page(&b).await, &rid);
    form.values.insert("git_pin".into(), OTHER_PIN.into());
    form.set("title", "A title");
    b.submit(&form, 303).await;
    let r = stored(&b, &rid);
    assert_eq!(r.git_pin.as_deref(), Some(PIN));
    assert_eq!(r.title.as_deref(), Some("A title"));

    // The links' Edit route does not write one on a repository either.
    let link_form = Form::read(&page(&b).await, "form[action$='/resources/ref001'] button");
    assert!(!link_form.values.contains_key("git_pin"));
    assert!(!page(&b).await.select("[name=git_pin]").exists());
}

#[tokio::test]
async fn the_repository_routes_refuse_what_is_not_a_repository_or_does_not_exist() {
    let b = Browser::new("store-v12", false).await;
    let rid = make(&b, ADDRESS, None, Some("Plan"));
    let mut form = edit_form(&page(&b).await, &rid);
    let written = files(&b);
    let fresh = form.values["hash"].clone();
    let stale = Hash::of(b"an older version").to_string();
    // What is not a repository, or is not there, is refused as it is, whether the version the
    // form carries is the current one or not: the target is found before the version is read.
    for hash in [&fresh, &stale] {
        form.set("hash", hash);
        // The link of the item is not a repository.
        form.action = format!("/items/{ITEM}/repositories/ref001");
        b.submit(&form, 400).await;
        form.action = format!("/items/{ITEM}/repositories/nosuch");
        b.submit(&form, 404).await;
        form.action = format!("/items/01M8RQKSEG0000000000000999/repositories/{rid}");
        b.submit(&form, 404).await;
    }
    assert_eq!(files(&b), written);

    // A stale post to a repository that is there is still the 409 with the typed text.
    form.action = format!("/items/{ITEM}/repositories/{rid}");
    form.set("title", "Typed title");
    let doc = document(b.submit(&form, 409).await).await;
    let again = doc.select(&format!(
        "details[data-pop][open]:has(form[action$='/repositories/{rid}']) form[data-unsaved]"
    ));
    assert_eq!(again.length(), 1);
    assert_eq!(
        again.select("input[name=title]").attr("value").as_deref(),
        Some("Typed title")
    );
    assert_eq!(files(&b), written);

    // The archive route has no copy to make of a repository.
    let doc = page(&b).await;
    let mut archive = Form::read(&doc, "form[action$='/resources/ref001/archive'] button");
    archive.action = format!("/items/{ITEM}/resources/{rid}/archive");
    let response = b.submit(&archive, 422).await;
    let refused = document(response).await;
    assert!(refused.text().contains("a repository has no archived copy"));
    assert_eq!(files(&b), written);

    // One that was deleted after the form was drawn is gone, as it is for a fresh post: the
    // form is stale and its repository is not there, and the answer is the 404.
    let (_, hash) = load(&b);
    ops::remove_resource(&b.store, &item_id(), &rid, Expect::Hash(hash), "fixture").unwrap();
    let written = files(&b);
    b.submit(&form, 404).await;
    assert_eq!(files(&b), written);
}

#[tokio::test]
async fn a_post_without_a_version_or_with_a_wrong_one_is_refused_and_writes_nothing() {
    let b = Browser::new("store-v12", false).await;
    let written = files(&b);
    let mut form = add_form(&page(&b).await);
    form.set("address", ADDRESS);
    form.values.remove("hash");
    let doc = document(b.submit(&form, 422).await).await;
    assert!(
        text(&doc.select("details[data-pop][open] [role=alert]")).contains("invalid item version")
    );
    form.values.insert("hash".into(), "nonsense".into());
    b.submit(&form, 422).await;
    form.values
        .insert("hash".into(), Hash::of(b"an older version").to_string());
    b.submit(&form, 409).await;
    assert_eq!(files(&b), written);
}

#[tokio::test]
async fn the_address_is_escaped_text_in_the_card_the_forms_and_the_other_places_that_name_it() {
    let b = Browser::new("store-v12", false).await;
    let rid = make(
        &b,
        "https://example.org/team/plan.git",
        None,
        Some("<b>bold</b> & \"quoted\""),
    );
    let doc = page(&b).await;
    let card = card(&doc, &rid);
    assert_eq!(
        text(&card.select(".resource-name")),
        "<b>bold</b> & \"quoted\"",
        "a title is text"
    );
    assert!(!card.select("b").exists());
    // The Note page's crumb and the Activity timeline name the resource by its title, else its
    // address: never an empty link.
    let untitled = make(&b, "owner/repo", None, None);
    let note = b
        .get(&format!("/items/{ITEM}/resources/{untitled}/note"))
        .await;
    assert!(
        text(&note.select("[aria-current=page]")).contains("owner/repo"),
        "{}",
        note.select("nav").text()
    );
    let id = format!("01M8RQMD{}Q", "0".repeat(17));
    let events = b.store.dir().join(DocPath::events(&item_id()).to_string());
    let mut log = fs::read_to_string(&events).unwrap();
    for rid in [&untitled, &rid] {
        log.push_str(&format!(
            "{{\"id\":\"{id}\",\"at\":\"2026-12-01T12:00:30Z\",\"actor\":\"fixture\",\"type\":\"archived\",\"resource\":\"{rid}\"}}\n"
        ));
    }
    fs::write(&events, log).unwrap();
    let doc = page(&b).await;
    let links: Vec<String> = doc
        .select("[data-activity-list] a[href^='#resource-']")
        .iter()
        .map(|a| text(&a))
        .collect();
    assert!(
        links.iter().any(|l| l == "owner/repo"),
        "the address stands in for a missing title: {links:?}"
    );
    assert!(links.iter().all(|l| !l.is_empty()), "{links:?}");
}

#[tokio::test]
async fn no_other_page_lists_a_repository() {
    let b = Browser::new("store-v12", false).await;
    let rid = make(
        &b,
        "https://example.org/team/uniquely-named.git",
        None,
        Some("Uniquely titled"),
    );
    pin(&b, &rid, PIN);
    for path in [
        "/items".to_owned(),
        "/items?q=Lovelace".to_owned(),
        format!("/items/{ITEM}/peek"),
        "/board".to_owned(),
        "/labels".to_owned(),
        "/workflows".to_owned(),
        format!("/items/{ITEM}/move"),
        format!("/items/{ITEM}/edit"),
        format!("/items/{ITEM}/workflow"),
    ] {
        let doc = b.get(&path).await;
        let html = doc.html().to_string();
        assert!(!html.contains("uniquely-named"), "{path}");
        assert!(!html.contains("Uniquely titled"), "{path}");
        assert!(!html.contains("data-repo"), "{path}");
        assert!(!html.contains("data-clone"), "{path}");
        assert!(!html.contains(&PIN[..7]), "{path}");
    }
}

#[tokio::test]
async fn the_page_has_no_inline_script_or_style_and_copy_is_the_scripts_gesture() {
    let b = Browser::new("store-v12", false).await;
    let rid = make(&b, ADDRESS, Some("main"), Some("Plan"));
    pin(&b, &rid, PIN);
    // `get` refuses inline script and style as well; here the shipped script is read.
    let doc = page(&b).await;
    assert!(!doc.select("[style], style, script:not([src])").exists());
    assert!(!doc.select("[onclick], [onerror], [onload]").exists());
    let script = fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/js/ui.js"),
    )
    .unwrap();
    assert!(script.contains("button[data-copy]"));
    assert!(script.contains("navigator.clipboard.writeText"));
    assert!(script.contains("[data-clone]") && script.contains("[data-repo]"));
    // Without it the buttons stay `hidden` and the commands stay selectable text.
    let hidden = doc.select("button[data-copy][hidden]").length();
    assert_eq!(hidden, doc.select("button[data-copy]").length());
    assert_eq!(hidden, 2);
}

#[tokio::test]
async fn noted_server_does_not_link_noted_git_and_starts_no_process() {
    let manifest =
        fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml"))
            .unwrap();
    assert!(!manifest.contains("noted-git"));

    fn sources(dir: &std::path::Path, into: &mut Vec<std::path::PathBuf>) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                sources(&path, into);
            } else if path.extension().is_some_and(|e| e == "rs") {
                into.push(path);
            }
        }
    }
    // The server's own exit when it is told to stop; it starts nothing.
    const EXIT: &str =
        "tokio::select! { result = wait => result, () = signal() => std::process::exit(0) }";
    let mut found = Vec::new();
    sources(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        &mut found,
    );
    assert!(found.len() > 10, "the walk found the sources: {found:?}");
    let mut exits = 0;
    for path in &found {
        for (n, line) in fs::read_to_string(path).unwrap().lines().enumerate() {
            let code = line.trim();
            if code.starts_with("//") {
                continue;
            }
            let starts_a_process = ["Command::new", "process::", "noted_git", "noted-git"]
                .iter()
                .any(|needle| code.contains(needle));
            if code == EXIT && path.ends_with("lib.rs") {
                exits += 1;
            } else {
                assert!(
                    !starts_a_process,
                    "{}:{}: {code}",
                    path.strip_prefix(env!("CARGO_MANIFEST_DIR"))
                        .unwrap()
                        .display(),
                    n + 1
                );
            }
        }
    }
    assert_eq!(
        exits, 1,
        "the one `std::process::exit` of lib.rs, and no other"
    );
}

/// Makes the copy of `store-v12` that `shots.mjs` looks at (WP-178): a pinned repository, one
/// that is not pinned, an `http` one, and one whose stored address fails its check. Run by hand
/// with `NOTED_SHOTS_STORE` set to an empty directory, then `noted serve` that directory.
/// Without the variable it makes nothing and passes.
#[test]
#[ignore = "a helper, not a check: it writes the store that shots.mjs looks at, and needs NOTED_SHOTS_STORE set to an empty directory"]
fn make_the_store_that_the_shots_look_at() {
    let Ok(dir) = std::env::var("NOTED_SHOTS_STORE") else {
        eprintln!("NOTED_SHOTS_STORE is not set: nothing made");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    assert!(
        fs::read_dir(&dir).map_or(true, |mut entries| entries.next().is_none()),
        "{} is not empty",
        dir.display()
    );
    let from =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/store-v12");
    by_fixture::copy(&from, &dir);
    let store = Store::open(&dir).unwrap();
    let pinned = make_in(&store, ADDRESS, Some("main"), Some("Planning notes"));
    pin_in(&store, &pinned, PIN);
    make_in(&store, "owner/repo", None, None);
    make_in(
        &store,
        "http://example.org/team/old.git",
        Some("v1.2"),
        Some("The old mirror"),
    );
    let broken = make_in(
        &store,
        "https://example.org/team/broken.git",
        None,
        Some("A broken one"),
    );
    let path = dir.join(DocPath::item(&item_id()).to_string());
    let bytes = fs::read_to_string(&path).unwrap();
    let edited = bytes.replace(
        "git = \"https://example.org/team/broken.git\"",
        "git = \"ext::sh -c touch${IFS}x\"",
    );
    assert_ne!(bytes, edited, "the hand edit of {broken} landed");
    fs::write(&path, edited).unwrap();
}
