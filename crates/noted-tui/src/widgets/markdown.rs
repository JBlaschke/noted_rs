//! Render store Markdown as themed, wrapped terminal rows without resolving external resources.

use noted_core::Index;
use ratatui::{
    style::{Modifier, Style},
    text::{Line, Span},
};
use tui_markdown::{
    AlertKind, Options, StyleSheet,
    pulldown_cmark::{
        CodeBlockKind, Event, LinkType, Options as ParseOptions, Parser, Tag, TagEnd,
    },
};

use crate::theme::{Theme, wrap_indented};

impl StyleSheet for Theme {
    fn heading(&self, _: u8) -> Style {
        self.selected()
    }
    fn code(&self) -> Style {
        self.dim()
            .remove_modifier(Modifier::BOLD | Modifier::ITALIC)
    }
    fn link(&self) -> Style {
        self.accent().add_modifier(Modifier::UNDERLINED)
    }
    fn blockquote(&self) -> Style {
        self.dim()
    }
    fn metadata_block(&self) -> Style {
        self.dim()
    }
    fn math_inline(&self) -> Style {
        Style::default()
    }
    fn math_display(&self) -> Style {
        Style::default()
    }
    fn alert(&self, _: AlertKind) -> Style {
        self.selected()
    }
    fn alert_icon(&self, _: AlertKind) -> &str {
        ""
    }
    fn table_header(&self) -> Style {
        self.selected()
    }
    fn table_border(&self) -> Style {
        self.dim().remove_modifier(Modifier::BOLD)
    }
    fn list_marker(&self) -> Style {
        self.dim()
    }
    // Preformatted link labels enter the renderer as literal inline spans (see below).
    fn html(&self) -> Style {
        self.link()
    }
}

/// Render a body against the currently displayed index at the available display width.
pub fn render(
    body: &str,
    index: &Index,
    theme: &Theme,
    width: u16,
    budget: &mut noted_highlight::Budget,
) -> Vec<Line<'static>> {
    let mut parsed = Parser::new_ext(
        body,
        ParseOptions::ENABLE_STRIKETHROUGH
            | ParseOptions::ENABLE_TASKLISTS
            | ParseOptions::ENABLE_HEADING_ATTRIBUTES
            | ParseOptions::ENABLE_YAML_STYLE_METADATA_BLOCKS
            | ParseOptions::ENABLE_SUPERSCRIPT
            | ParseOptions::ENABLE_SUBSCRIPT
            | ParseOptions::ENABLE_MATH
            | ParseOptions::ENABLE_FOOTNOTES
            | ParseOptions::ENABLE_DEFINITION_LIST
            | ParseOptions::ENABLE_GFM
            | ParseOptions::ENABLE_TABLES,
    );
    let mut events = Vec::new();
    // Keep code rows in parser order. tui-markdown still handles block spacing, list
    // and quote prefixes; its code line style distinguishes these from inline code.
    let mut code_rows = std::collections::VecDeque::new();
    while let Some(event) = parsed.next() {
        match event {
            Event::Start(Tag::CodeBlock(kind)) => {
                let lang = match &kind {
                    CodeBlockKind::Fenced(info) => noted_highlight::Lang::from_info(info),
                    CodeBlockKind::Indented => None,
                };
                events.push(Event::Start(Tag::CodeBlock(kind)));
                let mut code = String::new();
                for part in parsed
                    .by_ref()
                    .take_while(|e| *e != Event::End(TagEnd::CodeBlock))
                {
                    if let Event::Text(text) = part {
                        code.push_str(&text);
                    }
                }
                code_rows.push_back(None); // Opening fence.
                let source = code.strip_suffix('\n').unwrap_or(&code);
                if let Some(lang) = lang
                    && !code.is_empty()
                {
                    code_rows.extend(
                        noted_highlight::block(
                            lang,
                            source,
                            noted_core::limits::HIGHLIGHT_MAX_LINE_BYTES,
                            budget,
                        )
                        .into_iter()
                        .map(Some),
                    );
                } else {
                    code_rows.extend(code.lines().map(|_| None));
                }
                events.push(Event::Text(code.into()));
                events.push(Event::End(TagEnd::CodeBlock));
                code_rows.push_back(None); // Closing fence.
            }
            Event::Start(Tag::Heading { .. }) => {
                events.push(Event::Start(Tag::Paragraph));
                events.push(Event::Start(Tag::Strong));
            }
            Event::End(TagEnd::Heading(_)) => {
                events.push(Event::End(TagEnd::Strong));
                events.push(Event::End(TagEnd::Paragraph));
            }
            Event::Start(Tag::Link {
                ref dest_url,
                link_type,
                ..
            }) => {
                let label = if let Some(target) = dest_url.strip_prefix("noted:") {
                    let title = target
                        .parse()
                        .ok()
                        .and_then(|id| index.get(&id))
                        .map(|e| e.title.clone())
                        .unwrap_or_else(|| format!("missing {target}"));
                    Some(format!("{} {title}", if theme.ascii { "->" } else { "→" }))
                } else if matches!(link_type, LinkType::Autolink | LinkType::Email) {
                    Some(dest_url.to_string())
                } else {
                    None
                };
                if let Some(label) = label {
                    // Consume this link's original label. A literal inline event bypasses
                    // tui-markdown's automatic ` (destination)` suffix, including in tables.
                    parsed.by_ref().find(|e| *e == Event::End(TagEnd::Link));
                    events.push(Event::InlineHtml(label.into()));
                } else {
                    events.push(event);
                }
            }
            Event::InlineHtml(text) => events.push(Event::Text(text)),
            _ => events.push(event),
        }
    }
    let text = Options::new(*theme)
        .table_width(width.max(1))
        .render_events(events);
    text.lines
        .into_iter()
        .flat_map(|mut line| {
            if theme.ascii {
                for border in line
                    .spans
                    .iter_mut()
                    .filter(|s| s.style == theme.table_border())
                {
                    border.content = border
                        .content
                        .chars()
                        .map(|c| match c {
                            '│' => '|',
                            '─' => '-',
                            '┌' | '┐' | '└' | '┘' | '├' | '┤' | '┬' | '┴' | '┼' => {
                                '+'
                            }
                            c => c,
                        })
                        .collect::<String>()
                        .into();
                }
            }
            if line.style == theme.code()
                && let Some(Some(tokens)) = code_rows.pop_front()
                && let Some(source) = line.spans.pop()
            {
                line.style = Style::default();
                for prefix in &mut line.spans {
                    prefix.style = theme.dim();
                }
                let plain =
                    tokens.len() == 1 && tokens[0].kind == noted_highlight::TokenKind::Plain;
                for token in tokens {
                    let style = if plain {
                        theme.dim()
                    } else {
                        theme.syntax(token.kind)
                    };
                    if let Some(text) = source
                        .content
                        .get(token.start..token.end.min(source.content.len()))
                    {
                        line.push_span(Span::styled(text.to_owned(), style));
                    }
                }
            }
            let mut indent = 0;
            for span in &line.spans {
                let part = span.content.trim();
                if !(part.is_empty()
                    || part == ">"
                    || part == "-"
                    || part
                        .strip_suffix('.')
                        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())))
                {
                    break;
                }
                indent += span.width();
            }
            let mut rows = wrap_indented(&line, width, indent);
            if theme.no_color {
                for span in rows.iter_mut().flat_map(|line| &mut line.spans) {
                    span.style.add_modifier &=
                        Modifier::BOLD | Modifier::DIM | Modifier::ITALIC | Modifier::UNDERLINED;
                }
            }
            rows
        })
        .collect()
}
