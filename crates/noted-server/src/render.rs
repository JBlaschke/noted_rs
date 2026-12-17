//! Markdown to sanitized HTML for the pages (D15, end of §10.2).

use std::collections::HashMap;

use noted_core::{Hash, Index, ItemId, Resource};
use noted_highlight::{Lang, TokenKind};
use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd, html};

/// What rendering needs to know about the item whose body is rendered.
#[derive(Debug, Clone, Copy)]
pub struct RenderCtx<'a> {
    /// Highlighting allowance shared by this page's texts.
    pub budget: &'a std::cell::RefCell<noted_highlight::Budget>,
    /// Decides whether a `noted:` link is known or broken.
    pub index: &'a Index,
    /// The item's resources: a link whose URL equals one with an archive gets an "archived
    /// copy" link to `/blobs/{sha256}`.
    pub resources: &'a [Resource],
}

/// Renders a body: `pulldown-cmark` with tables, task lists, strikethrough and footnotes;
/// `noted:` links rewritten to `/items/{id}` (class `broken` when unknown); the result
/// passed through `ammonia`.
pub fn render_markdown(body: &str, ctx: &RenderCtx<'_>) -> String {
    MarkdownPage::new(*ctx).render(body, None)
}

/// Shared lookup, sanitizer and highlighting budget for the texts of one page.
pub(crate) struct MarkdownPage<'a> {
    ctx: RenderCtx<'a>,
    archives: HashMap<&'a str, Hash>,
    sanitizer: ammonia::Builder<'static>,
}

impl<'a> MarkdownPage<'a> {
    pub(crate) fn new(ctx: RenderCtx<'a>) -> Self {
        let mut archives = HashMap::new();
        for resource in ctx.resources {
            if let Some(hash) = resource.archive
                && let Some((scheme, _)) = resource.url.split_once("://")
                && (scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http"))
            {
                archives.entry(resource.url.as_str()).or_insert(hash);
            }
        }
        Self {
            ctx,
            archives,
            sanitizer: sanitizer(),
        }
    }

    /// The body retains its legacy footnote targets; other regions supply a unique page-local key.
    pub(crate) fn render(&self, body: &str, region: Option<&str>) -> String {
        let ctx = &self.ctx;
        let options = Options::ENABLE_TABLES
            | Options::ENABLE_TASKLISTS
            | Options::ENABLE_STRIKETHROUGH
            | Options::ENABLE_FOOTNOTES;
        let mut companion = None;
        let mut autolink_label = None;
        let mut image_depth = 0;
        let mut parser = Parser::new_ext(body, options);
        let highlighted = std::iter::from_fn(|| {
            let event = parser.next()?;
            if let Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(info))) = &event
                && let Some(lang) = Lang::from_info(info)
            {
                let mut source = String::new();
                for part in parser.by_ref() {
                    match part {
                        Event::End(TagEnd::CodeBlock) => break,
                        Event::Text(text) => source.push_str(&text),
                        _ => {}
                    }
                }
                Some(Event::Html(highlight_fence(lang, &source, ctx).into()))
            } else {
                Some(event)
            }
        });
        let events = highlighted.flat_map(|mut event| {
        let mut before = None;
        let mut after = None;
        match &mut event {
            Event::Start(Tag::Table(_)) => {
                let opening = concat!(
                    r#"<p class="table-hint">Wide table? Scroll sideways to see all columns.</p>"#,
                    r#"<div class="table-scroll" tabindex="0">"#,
                );
                before = Some(Event::Html(opening.into()));
            }
            Event::End(TagEnd::Table) => after = Some(Event::Html("</div>".into())),
            Event::Start(Tag::Image { .. }) => image_depth += 1,
            Event::End(TagEnd::Image) => image_depth -= 1,
            _ if image_depth != 0 => {} // Image descriptions are plain text.
            Event::Start(Tag::Link {
                dest_url, title, link_type, ..
            }) => {
                companion = self.archives.get(dest_url.as_ref()).copied();
                if let Some(id) = dest_url
                    .strip_prefix("noted:")
                    .and_then(|s| s.parse::<ItemId>().ok())
                {
                    let href = format!("/items/{id}");
                    let target = ctx.index.get(&id);
                    if *link_type == pulldown_cmark::LinkType::Autolink {
                        autolink_label = Some(target.map_or("missing item", |entry| entry.title.as_str()));
                        if target.is_none() { *title = id.to_string().into(); }
                    }
                    if target.is_none() {
                        let title = (!title.is_empty()).then_some(title.as_ref());
                        let attrs =
                            maud::html! { a.broken href=(href) title=[title] {} }.into_string();
                        event = Event::Html(attrs.trim_end_matches("</a>").to_owned().into());
                    } else {
                        *dest_url = href.into();
                    }
                }
            }
            Event::Text(text) => {
                if let Some(label) = autolink_label.take() {
                    *text = label.into();
                }
            }
            Event::End(TagEnd::Link) => {
                if let Some(hash) = companion.take() {
                    after = Some(Event::Html(
                        format!(" <a href=\"/blobs/{hash}\">archived copy</a>").into(),
                    ));
                }
            }
            Event::Start(Tag::FootnoteDefinition(name)) | Event::FootnoteReference(name) => {
                *name = format!("noted-fn-{}", footnote_hash(region, name)).into();
            }
            _ => {}
        }
        before.into_iter().chain(std::iter::once(event)).chain(after)
    });
        let mut rendered = String::new();
        html::push_html(&mut rendered, events);
        self.sanitizer.clean(&rendered).to_string()
    }
}

fn footnote_hash(region: Option<&str>, name: &str) -> Hash {
    let Some(region) = region else {
        return Hash::of(name.as_bytes());
    };
    // A legacy UTF-8 label cannot start with 0xff. The length separates the key from the label.
    let mut hash = noted_core::Hasher::new();
    hash.update(&[0xff]);
    hash.update(&(region.len() as u64).to_be_bytes());
    hash.update(region.as_bytes());
    hash.update(name.as_bytes());
    hash.finish()
}

fn sanitizer() -> ammonia::Builder<'static> {
    let span_classes = TokenKind::ALL
        .into_iter()
        .map(TokenKind::class)
        .filter(|class| !class.is_empty());
    let mut builder = ammonia::Builder::default();
    builder
        .add_allowed_classes("pre", &["syn-code"])
        .add_allowed_classes("span", span_classes)
        .add_allowed_classes("a", &["broken"])
        .add_allowed_classes("p", &["table-hint"])
        .add_allowed_classes("div", &["table-scroll"])
        .add_tag_attribute_values("div", "tabindex", &["0"])
        .add_tags(&["input"])
        .set_tag_attribute_value("input", "type", "checkbox")
        .set_tag_attribute_value("input", "disabled", "")
        .add_tag_attribute_values("input", "checked", &[""])
        .add_tag_attributes("div", &["id"])
        .attribute_filter(|_, attr, value| {
            if attr == "id"
                && !value
                    .strip_prefix("noted-fn-")
                    .is_some_and(|s| s.parse::<Hash>().is_ok())
            {
                None
            } else {
                Some(value.into())
            }
        });
    builder
}

fn highlight_fence(lang: Lang, source: &str, ctx: &RenderCtx<'_>) -> String {
    let lines = noted_highlight::block(
        lang,
        source,
        noted_core::limits::HIGHLIGHT_MAX_LINE_BYTES,
        &mut ctx.budget.borrow_mut(),
    );
    maud::html! {
        pre.syn-code { code {
            @for (i, (text, spans)) in source.split('\n').zip(lines).enumerate() {
                @if i != 0 { "\n" }
                @for span in spans {
                    @let token = &text[span.start..span.end];
                    @if span.kind == TokenKind::Plain { (token) }
                    @else { span class=(span.kind.class()) { (token) } }
                }
            }
        } }
    }
    .into_string()
}

/// The shared highlighting allowance for one rendered page.
pub fn page_budget() -> noted_highlight::Budget {
    use noted_core::limits::{HIGHLIGHT_MAX_BYTES, HIGHLIGHT_PAGE_TIME};
    noted_highlight::Budget::new(HIGHLIGHT_MAX_BYTES, HIGHLIGHT_PAGE_TIME)
}
