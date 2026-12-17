use dom_query::Document;
use noted_core::{
    Index, Item, ItemId, Kind, StageStatus, Store, TodoState,
    events::{Event, EventKind},
    ops,
};
use noted_server::pages::activity::timeline;
use std::{fs, path::Path};

fn copy_dir(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).unwrap();
    for file in src.read_dir().unwrap() {
        let file = file.unwrap();
        let target = dst.join(file.file_name());
        if file.file_type().unwrap().is_dir() {
            copy_dir(&file.path(), &target);
        } else {
            fs::copy(file.path(), target).unwrap();
        }
    }
}

fn fixture() -> (Item, Index) {
    let dir = tempfile::tempdir().unwrap();
    copy_dir(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/store-v12"),
        dir.path(),
    );
    let store = Store::open(dir.path()).unwrap();
    let id = "01M8RQKSEG0000000000000002".parse().unwrap();
    (
        ops::load_item(&store, &id).unwrap().0,
        Index::build(&store).unwrap(),
    )
}

fn event(day: u8, minute: u8, actor: &str, kind: EventKind) -> Event {
    Event {
        id: ItemId::generate(),
        at: format!("2026-12-{day:02}T02:{minute:02}:00Z")
            .parse()
            .unwrap(),
        actor: actor.into(),
        kind,
    }
}

#[test]
fn timeline_links_and_folds_the_item_log() {
    let (item, index) = fixture();
    let stage = |id: &str, to| EventKind::Stage {
        stage: id.into(),
        from: StageStatus::NotStarted,
        to,
    };
    let state = |from, to| EventKind::State { from, to };
    let comment = |text: &str| EventKind::Comment { text: text.into() };
    let log = vec![
        event(14, 0, "sample", EventKind::Created),
        event(15, 0, "sample", stage("s20003", StageStatus::InProgress)),
        event(15, 1, "sample", stage("s20003", StageStatus::Blocked)),
        event(15, 2, "sample", stage("gone", StageStatus::Skipped)),
        event(15, 3, "sample", stage("s20003", StageStatus::NotStarted)),
        event(
            15,
            4,
            "sample",
            EventKind::Moved {
                parent: item.parent,
            },
        ),
        event(15, 5, "sample", EventKind::Moved { parent: None }),
        event(
            15,
            6,
            "sample",
            EventKind::Archived {
                resource: "ref001".into(),
            },
        ),
        event(
            15,
            7,
            "sample",
            state(TodoState::Open, TodoState::Cancelled),
        ),
        event(
            15,
            8,
            "sample",
            state(TodoState::Cancelled, TodoState::Open),
        ),
        event(15, 9, "sample", stage("s20003", StageStatus::Done)),
        event(15, 9, "sample", state(TodoState::Open, TodoState::Done)),
        event(15, 9, "other", state(TodoState::Open, TodoState::Done)),
        event(15, 10, "sample", comment("earlier day")),
        event(16, 0, "sample", comment("<b>plain text</b>")),
        event(16, 1, "sample", comment("newer")),
        event(16, 2, "other", comment("latest")),
    ];
    let now = "2026-12-16T12:00Z[UTC]".parse().unwrap();
    let doc =
        Document::from(timeline(&item, &log, &index, &Default::default(), &now).into_string());
    let headings: Vec<_> = doc
        .select("h3")
        .iter()
        .map(|h| h.text().to_string())
        .collect();
    assert_eq!(headings, ["Today", "Yesterday", "Monday 14 December 2026"]);
    let text = doc.select("[data-activity-list]").text();
    for phrase in [
        "created this todo",
        "started Send welcome mail",
        "marked Send welcome mail blocked",
        "skipped a removed stage",
        "reset Send welcome mail and 3 more",
        "moved it under",
        "moved it to the top level",
        "archived Sample account guide",
        "cancelled the todo",
        "reopened the todo",
        "marked Send welcome mail done, which finished the todo",
        "other finished the todo",
        "sample commented and 1 more",
        "other commented",
    ] {
        assert!(text.contains(phrase), "missing {phrase} in {text}");
    }
    assert_eq!(
        doc.select("[data-activity-count]").text().as_ref(),
        "Activity · 17"
    );
    assert_eq!(doc.select("li > time[datetime]").length(), log.len() - 1);
    for row in doc.select("li.event").iter() {
        assert!(row.children().filter("strong").exists());
        assert!(row.children().filter("[aria-hidden=true]").exists());
    }
    let first = doc
        .select("[data-activity-list] > ol")
        .first()
        .children()
        .filter("li");
    assert_eq!(first.length(), 2);
    assert_eq!(
        first.first().select("time").attr("datetime").as_deref(),
        Some("2026-12-16T02:02:00Z")
    );
    assert_eq!(
        first.select("details .event-comment").text().as_ref(),
        "<b>plain text</b>"
    );
    assert!(
        !doc.select(".event-comment b, a[href='#stage-gone']")
            .exists()
    );
    for (href, title) in [
        ("#stage-s20003", "Send welcome mail"),
        ("#resource-ref001", "Sample account guide"),
        ("/items/01M8RQKRF80000000000000001", "Operations"),
    ] {
        assert_eq!(
            doc.select(&format!("a[href='{href}']"))
                .first()
                .text()
                .as_ref(),
            title
        );
    }
}

#[test]
fn same_log_uses_page_definitions_and_server_civil_time() {
    let (mut item, index) = fixture();
    item.kind = Kind::Note;
    let log = [
        event(14, 0, "sample", EventKind::Created),
        event(
            16,
            0,
            "sample",
            EventKind::Labels {
                added: vec!["doing".into(), "custom".into()],
                removed: vec!["todo".into()],
            },
        ),
    ];
    for (zone, heading, clock) in [
        ("UTC", "Today", "02:00"),
        ("America/Los_Angeles", "Yesterday", "18:00"),
    ] {
        let now: jiff::Timestamp = "2026-12-16T12:00Z".parse().unwrap();
        let now = now.in_tz(zone).unwrap();
        for colored in [true, false] {
            let defs = if colored {
                noted_core::label::default_labels().into_iter().collect()
            } else {
                Default::default()
            };
            let doc = Document::from(timeline(&item, &log, &index, &defs, &now).into_string());
            assert_eq!(doc.select("h3").first().text().as_ref(), heading);
            let row = doc.select("li").first();
            assert_eq!(row.select("time").text().as_ref(), clock);
            assert_eq!(
                row.select("time").attr("datetime").as_deref(),
                Some("2026-12-16T02:00:00Z")
            );
            assert!(row.text().contains("added doing and custom, removed todo"));
            assert_eq!(
                row.select("a.l-doing[href='/labels/doing']").exists(),
                colored
            );
            assert_eq!(
                row.select("a[class=label][href='/labels/doing']").exists(),
                !colored
            );
            assert!(row.select("a[class=label][href='/labels/custom']").exists());
            assert!(doc.select("li").last().text().contains("created this note"));
        }
    }
}

#[test]
fn derived_state_belongs_to_the_preceding_stage_in_the_same_second() {
    let (item, index) = fixture();
    let log = [
        event(
            15,
            0,
            "sample",
            EventKind::Stage {
                stage: "s20003".into(),
                from: StageStatus::InProgress,
                to: StageStatus::Done,
            },
        ),
        event(
            15,
            0,
            "sample",
            EventKind::State {
                from: TodoState::Open,
                to: TodoState::Done,
            },
        ),
        event(
            15,
            0,
            "sample",
            EventKind::Stage {
                stage: "s20001".into(),
                from: StageStatus::Done,
                to: StageStatus::Skipped,
            },
        ),
        event(
            16,
            0,
            "sample",
            EventKind::State {
                from: TodoState::Cancelled,
                to: TodoState::Done,
            },
        ),
    ];
    let now = "2026-12-16T12:00Z[UTC]".parse().unwrap();
    let doc =
        Document::from(timeline(&item, &log, &index, &Default::default(), &now).into_string());
    assert!(
        doc.select("li")
            .first()
            .text()
            .contains("reopened the todo")
    );
    assert!(
        doc.select("details li")
            .text()
            .contains("marked Send welcome mail done, which finished the todo")
    );
}

fn same_second(kinds: impl IntoIterator<Item = EventKind>) -> Vec<Event> {
    kinds
        .into_iter()
        .map(|kind| event(16, 0, "sample", kind))
        .collect()
}

fn stage_change(id: &str, from: StageStatus, to: StageStatus) -> EventKind {
    EventKind::Stage {
        stage: id.into(),
        from,
        to,
    }
}

fn render_log(item: &Item, index: &Index, events: &[Event]) -> Document {
    let now = "2026-12-16T12:00Z[UTC]".parse().unwrap();
    Document::from(timeline(item, events, index, &Default::default(), &now).into_string())
}

#[test]
fn cancellation_is_not_a_stage_consequence() {
    let (item, index) = fixture();
    let log = same_second([
        stage_change("s20003", StageStatus::InProgress, StageStatus::Done),
        EventKind::State {
            from: TodoState::Open,
            to: TodoState::Done,
        },
        EventKind::State {
            from: TodoState::Done,
            to: TodoState::Cancelled,
        },
    ]);
    let doc = render_log(&item, &index, &log);
    let rows = doc.select("[data-activity-list] > ol > li");
    assert_eq!(rows.length(), 2);
    assert!(rows.first().text().contains("sample cancelled the todo"));
    assert!(
        rows.last()
            .text()
            .contains("marked Send welcome mail done, which finished the todo")
    );

    for (stage, state) in [
        (
            stage_change("s20003", StageStatus::Skipped, StageStatus::Blocked),
            EventKind::State {
                from: TodoState::Cancelled,
                to: TodoState::Open,
            },
        ),
        (
            stage_change("s20003", StageStatus::Done, StageStatus::Skipped),
            EventKind::State {
                from: TodoState::Open,
                to: TodoState::Done,
            },
        ),
        (
            stage_change("s20003", StageStatus::InProgress, StageStatus::Blocked),
            EventKind::State {
                from: TodoState::Done,
                to: TodoState::Open,
            },
        ),
    ] {
        let doc = render_log(&item, &index, &same_second([stage, state]));
        assert_eq!(doc.select("[data-activity-list] > ol > li").length(), 2);
        assert!(!doc.select("li").text().contains(", which"));
    }
}

#[test]
fn merged_states_match_only_the_corresponding_stage_direction() {
    let (item, index) = fixture();
    for status in [StageStatus::Done, StageStatus::Skipped] {
        let log = same_second([
            stage_change("s20003", StageStatus::InProgress, status),
            EventKind::State {
                from: TodoState::Open,
                to: TodoState::Done,
            },
            EventKind::State {
                from: TodoState::Done,
                to: TodoState::Open,
            },
            stage_change("s20003", status, StageStatus::NotStarted),
        ]);
        let doc = render_log(&item, &index, &log);
        assert_eq!(doc.select("li.event").length(), 2);
        let sentence = if status == StageStatus::Done {
            "marked Send welcome mail done"
        } else {
            "skipped Send welcome mail"
        };
        assert!(
            doc.select("details li")
                .text()
                .contains(&format!("{sentence}, which finished the todo"))
        );
        assert!(
            doc.select("li")
                .first()
                .text()
                .contains("reset Send welcome mail, which reopened the todo")
        );
    }
}

#[test]
fn adjacent_pairs_leave_ambiguous_same_second_records_visible() {
    let (item, index) = fixture();
    let finished = || EventKind::State {
        from: TodoState::Open,
        to: TodoState::Done,
    };
    let reopened = || EventKind::State {
        from: TodoState::Done,
        to: TodoState::Open,
    };
    let log = same_second([
        finished(), // Removing the last unfinished stage logs only the state change.
        stage_change("s20003", StageStatus::Done, StageStatus::NotStarted),
        reopened(),
        stage_change("s20003", StageStatus::NotStarted, StageStatus::Done),
        finished(),
        reopened(), // Adding two unfinished stages reopens the todo.
        stage_change("s20002", StageStatus::NotStarted, StageStatus::Done),
    ]);
    let doc = render_log(&item, &index, &log);
    assert_eq!(doc.select("li.event > time[datetime]").length(), 5);
    doc.select(".event-icon, time").remove();
    assert_eq!(
        doc.select("details li").text().trim(),
        "sample reset Send welcome mail, which reopened the todo"
    );
    doc.select("details").remove();
    let rows: Vec<_> = doc
        .select("[data-activity-list] > ol > li")
        .iter()
        .map(|row| row.text().trim().to_owned())
        .collect();
    assert_eq!(
        rows,
        [
            "sample marked Provision Slurm account done",
            "sample reopened the todo",
            "sample marked Send welcome mail done, which finished the todo and 1 more",
            "sample finished the todo",
        ]
    );
}

#[test]
fn spare_compatible_stages_do_not_take_a_nearer_stages_consequence() {
    let (item, index) = fixture();
    let finish = |id| stage_change(id, StageStatus::InProgress, StageStatus::Done);
    let log = same_second([
        finish("s20001"),
        finish("s20002"),
        EventKind::State {
            from: TodoState::Open,
            to: TodoState::Done,
        },
        finish("s20003"),
    ]);
    let doc = render_log(&item, &index, &log);
    let text = doc.select("[data-activity-list]").text();
    assert_eq!(doc.select("li > time").length(), 3);
    assert_eq!(text.matches(", which finished the todo").count(), 1);
    assert!(text.contains("marked Provision Slurm account done, which finished the todo"));
}

#[test]
fn fold_in_log_order_then_display_groups_and_details_newest_first() {
    let (item, index) = fixture();
    let comment = |minute, text: &str| {
        event(
            16,
            minute,
            "sample",
            EventKind::Comment { text: text.into() },
        )
    };
    let mut log = vec![
        comment(3, "newest"),
        event(16, 1, "sample", EventKind::Moved { parent: None }),
        comment(2, "middle"),
    ];
    let doc = render_log(&item, &index, &log);
    let rows = doc.select("[data-activity-list] > ol > li");
    assert_eq!(rows.length(), 3);
    assert!(!doc.select("details").exists());
    assert_eq!(rows.select("time").text().as_ref(), "02:0302:0202:01");

    log.extend([comment(4, "latest in run"), comment(0, "oldest in run")]);
    let doc = render_log(&item, &index, &log);
    let rows = doc.select("[data-activity-list] > ol > li");
    assert_eq!(rows.length(), 3);
    let first = rows.first();
    assert!(first.text().contains("and 2 more"));
    assert_eq!(first.select("time").text().as_ref(), "02:0402:0202:00");
    assert_eq!(
        first.select("details .event-comment").text().as_ref(),
        "middleoldest in run"
    );
}

#[test]
fn archived_resources_have_readable_links_only_when_present() {
    let (mut item, index) = fixture();
    let archive = |resource: &str| EventKind::Archived {
        resource: resource.into(),
    };
    let log = same_second([archive("ref001"), archive("absent")]);
    for title in [None, Some(String::new()), Some("   ".into())] {
        item.resources[0].title = title;
        assert!(item.validate().is_empty());
        let doc = render_log(&item, &index, &log);
        assert_eq!(
            doc.select("a[href='#resource-ref001']").text().as_ref(),
            item.resources[0].url
        );
        assert!(
            doc.select("li")
                .first()
                .text()
                .contains("archived a removed resource")
        );
        assert!(!doc.select("a[href='#resource-absent']").exists());
        assert_eq!(doc.select("time[datetime]").length(), 2);
    }
}
