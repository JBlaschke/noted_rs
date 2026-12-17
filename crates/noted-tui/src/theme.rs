//! Glyphs and styles, in the Unicode and the ASCII form (§9).

use noted_core::{Entry, Kind, StageStatus, WorkState};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use unicode_width::UnicodeWidthStr;

/// Word-wrap a styled line by display width, splitting long words only between graphemes.
pub fn wrap(line: &Line<'_>, width: u16) -> Vec<Line<'static>> {
    wrap_indented(line, width, 0)
}

pub(crate) fn wrap_indented(line: &Line<'_>, width: u16, indent: usize) -> Vec<Line<'static>> {
    let width = usize::from(width.max(1));
    let indent = indent.min(width.saturating_sub(1));
    let glyphs: Vec<_> = line.styled_graphemes(Style::default()).collect();
    let mut rows = Vec::new();
    let mut row = Line::default();
    let mut cells = 0;
    let mut i = 0;
    while i < glyphs.len() {
        let start = i;
        while i < glyphs.len() && glyphs[i].symbol.trim().is_empty() {
            i += 1;
        }
        let word = i;
        while i < glyphs.len() && !glyphs[i].symbol.trim().is_empty() {
            i += 1;
        }
        let word_width: usize = glyphs[word..i].iter().map(|g| g.symbol.width()).sum();
        let spaces: usize = glyphs[start..word].iter().map(|g| g.symbol.width()).sum();
        let long_word = word_width > width - indent;
        let mut first = start;
        if cells > 0 && cells + spaces + word_width > width && word < i && !long_word {
            rows.push(std::mem::take(&mut row));
            row = Line::from(" ".repeat(indent));
            cells = indent;
            first = word;
        }
        let address = glyphs[word..i]
            .windows(3)
            .any(|s| s[0].symbol == ":" && s[1].symbol == "/" && s[2].symbol == "/");
        for (offset, g) in glyphs[first..i].iter().enumerate() {
            let w = g.symbol.width();
            // A recovery path can be much longer than the terminal. Prefer to keep each
            // component readable, including the filename the user will need to recover.
            let keep_together = if g.symbol == ":"
                && glyphs
                    .get(first + offset + 1..first + offset + 3)
                    .is_some_and(|s| s.iter().all(|g| g.symbol == "/"))
            {
                3
            } else if !address && long_word && first + offset > word && g.symbol == "/" {
                w + glyphs[first + offset + 1..i]
                    .iter()
                    .take_while(|g| g.symbol != "/")
                    .map(|g| g.symbol.width())
                    .sum::<usize>()
            } else {
                w
            };
            if cells > indent && cells + keep_together.min(width - indent) > width {
                rows.push(std::mem::take(&mut row));
                row = Line::from(" ".repeat(indent));
                cells = indent;
            }
            if let Some(last) = row.spans.last_mut()
                && last.style == g.style
            {
                last.content.to_mut().push_str(g.symbol);
            } else {
                row.spans.push(Span::styled(g.symbol.to_owned(), g.style));
            }
            cells += w;
        }
    }
    rows.push(row);
    rows
}

/// How to draw.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Theme {
    /// Use ASCII characters only (`ui.ascii`, `--ascii`).
    pub ascii: bool,
    /// Suppress terminal colours while keeping weight and underlining.
    pub no_color: bool,
}

impl Default for Theme {
    fn default() -> Self {
        Self {
            ascii: false,
            no_color: std::env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty()),
        }
    }
}

impl Theme {
    /// Apply a named foreground colour unless NO_COLOR was set.
    pub fn color(&self, color: Color) -> Style {
        if self.no_color {
            Style::default()
        } else {
            Style::default().fg(color)
        }
    }

    /// Accent used for focus, links and the composer outline.
    pub fn accent(&self) -> Style {
        self.color(Color::Cyan)
    }

    /// Secondary date, emphasized when it is overdue.
    pub fn due(&self, overdue: bool) -> Style {
        if overdue { self.error() } else { self.dim() }
    }

    /// The text divider between two adjacent regions.
    pub fn divider(&self) -> Span<'static> {
        Span::styled(if self.ascii { "|" } else { "│" }, self.dim())
    }

    /// The text of a current or inactive tab.
    pub fn tab<'a>(&self, label: &'a str, current: bool) -> Span<'a> {
        Span::styled(
            label,
            if current {
                self.accent().add_modifier(Modifier::BOLD)
            } else {
                self.dim()
            },
        )
    }

    /// Separator between compact labels.
    pub fn separator(&self) -> &'static str {
        if self.ascii { " | " } else { " · " }
    }

    /// Leading selection mark (also used by composers).
    pub fn mark(&self, selected: bool) -> Span<'static> {
        Span::styled(
            if !selected {
                "  "
            } else if self.ascii {
                "> "
            } else {
                "› "
            },
            self.accent(),
        )
    }

    /// Add selection to a row assembled from styled parts.
    pub fn row<'a>(&self, selected: bool, mut line: Line<'a>) -> Line<'a> {
        if selected {
            line = line.patch_style(self.selected());
        }
        line.spans.insert(0, self.mark(selected));
        line
    }

    /// A region heading, with optional secondary count.
    pub fn heading<'a>(&self, name: &'a str, count: Option<String>, focused: bool) -> Line<'a> {
        let base = if focused { self.accent() } else { self.dim() };
        let mut line = Line::from(Span::styled(name, base.add_modifier(Modifier::BOLD)));
        if let Some(count) = count {
            line.push_span(Span::styled(
                format!(" {count}"),
                self.dim().remove_modifier(Modifier::BOLD),
            ));
        }
        line
    }

    /// A subordinate line below a region row.
    pub fn detail<'a>(&self, text: impl Into<Span<'a>>) -> Line<'a> {
        Line::from(vec![
            Span::styled(if self.ascii { "  `- " } else { "  └ " }, self.dim()),
            text.into(),
        ])
    }

    /// Center an empty-view instruction in the body.
    pub fn empty(&self, frame: &mut ratatui::Frame, area: ratatui::layout::Rect, hint: &str) {
        let lines = wrap(&Line::styled(hint, self.dim()), area.width);
        let height = area
            .height
            .min(u16::try_from(lines.len()).unwrap_or(u16::MAX));
        let rect = ratatui::layout::Rect {
            y: area.y + (area.height - height).div_ceil(2),
            height,
            ..area
        };
        frame.render_widget(ratatui::widgets::Paragraph::new(lines).centered(), rect);
    }

    /// A composer outline, including its plain ASCII equivalent.
    pub fn composer<'a>(&self, title: &'a str) -> ratatui::widgets::Block<'a> {
        ratatui::widgets::Block::bordered()
            .border_set(Self::glyph_set(self.ascii))
            .border_style(self.border(true))
            .title(title)
    }

    /// The glyph of a stage status: `○ ◐ ⊘ ● ⊖`, in ASCII `[ ] [~] [!] [x] [-]`.
    pub fn stage(&self, status: StageStatus) -> &'static str {
        let (unicode, ascii) = match status {
            StageStatus::NotStarted => ("○", "[ ]"),
            StageStatus::InProgress => ("◐", "[~]"),
            StageStatus::Blocked => ("⊘", "[!]"),
            StageStatus::Done => ("●", "[x]"),
            StageStatus::Skipped => ("⊖", "[-]"),
        };
        if self.ascii { ascii } else { unicode }
    }

    /// The state glyph and colour used wherever a board todo appears.
    pub fn todo(&self, state: WorkState) -> Span<'static> {
        let status = match state {
            WorkState::Done => StageStatus::Done,
            WorkState::Cancelled => StageStatus::Skipped,
            WorkState::Blocked => StageStatus::Blocked,
            WorkState::InProgress => StageStatus::InProgress,
            WorkState::NotStarted => StageStatus::NotStarted,
        };
        Span::styled(self.stage(status), self.status(status))
    }

    /// The single identifying glyph of an indexed item.
    pub fn glyph(&self, entry: &Entry) -> Span<'static> {
        noted_core::work_state(entry)
            .map_or_else(|| Span::raw(self.kind(entry.kind)), |s| self.todo(s))
    }

    /// The glyph of an item kind in the tree.
    pub fn kind(&self, kind: Kind) -> &'static str {
        match kind {
            Kind::Note if self.ascii => "*",
            Kind::Note => "•",
            Kind::Todo => "",
        }
    }

    /// The glyphs of a tree row that is collapsed, expanded or has no children.
    pub fn fold(&self, expanded: Option<bool>) -> &'static str {
        match expanded {
            None => " ",
            Some(true) if self.ascii => "v",
            Some(false) if self.ascii => ">",
            Some(true) => "▾",
            Some(false) => "▸",
        }
    }

    /// The filled and the empty cell of a progress bar: `▰` and `▱`, in ASCII `#` and `.`.
    pub fn bar_cells(&self) -> (&'static str, &'static str) {
        if self.ascii {
            ("#", ".")
        } else {
            ("▰", "▱")
        }
    }

    /// The character that ends a text that was cut: `…`, in ASCII `~`.
    pub fn ellipsis(&self) -> &'static str {
        if self.ascii { "~" } else { "…" }
    }

    /// Fit a label in a fixed number of columns, reserving the last cell for an ellipsis.
    pub fn truncate(&self, text: &str, width: usize) -> String {
        if text.width() <= width {
            return text.to_owned();
        }
        if width == 0 {
            return String::new();
        }
        let mut out = String::new();
        let mut cells = 0;
        for glyph in Line::from(text).styled_graphemes(Style::default()) {
            cells += glyph.symbol.width();
            if cells >= width {
                break;
            }
            out.push_str(glyph.symbol);
        }
        out.push_str(self.ellipsis());
        out
    }

    /// The style of the selected row.
    pub fn selected(&self) -> Style {
        Style::default().add_modifier(Modifier::BOLD)
    }

    /// The style of secondary text (ids, dates, hints).
    pub fn dim(&self) -> Style {
        Style::default().add_modifier(Modifier::DIM)
    }

    /// The style of an error message.
    pub fn error(&self) -> Style {
        self.color(Color::Red)
    }

    /// The style of a stage status.
    pub fn status(&self, status: StageStatus) -> Style {
        match status {
            StageStatus::NotStarted | StageStatus::Skipped => self.dim(),
            StageStatus::Blocked => self.error(),
            StageStatus::Done => self.color(Color::Green),
            StageStatus::InProgress => self.color(Color::Blue),
        }
    }
}

impl Theme {
    /// Style of a focused or unfocused panel border.
    pub fn border(&self, focused: bool) -> Style {
        if focused { self.accent() } else { self.dim() }
    }
    /// The border glyphs for this theme.
    pub fn border_set(&self) -> ratatui::symbols::border::Set<'_> {
        Self::glyph_set(self.ascii)
    }
    fn glyph_set(ascii: bool) -> ratatui::symbols::border::Set<'static> {
        use ratatui::symbols::border;
        if ascii {
            border::Set {
                top_left: "+",
                top_right: "+",
                bottom_left: "+",
                bottom_right: "+",
                horizontal_top: "-",
                horizontal_bottom: "-",
                vertical_left: "|",
                vertical_right: "|",
            }
        } else {
            border::ROUNDED
        }
    }
    /// The terminal style for a highlighted token.
    pub fn syntax(&self, kind: noted_highlight::TokenKind) -> Style {
        use noted_highlight::TokenKind::*;
        match kind {
            Plain => Style::default(),
            Comment | Quote => self.dim().add_modifier(Modifier::ITALIC),
            Keyword if self.no_color => self.selected(),
            Keyword => self.color(Color::Magenta),
            String | Code | Inserted => self.color(Color::Green),
            Number => self.color(Color::Yellow),
            Function | Property => self.color(Color::Blue),
            Type => self.color(Color::Cyan),
            Mark => self.dim(),
            Heading | Strong => self.selected(),
            Link => self.accent().add_modifier(Modifier::UNDERLINED),
            Emphasis => Style::default().add_modifier(Modifier::ITALIC),
            Deleted => self.error(),
        }
    }
    /// The nearest named terminal colour for a label, or dim for a neutral label.
    pub fn label(&self, def: Option<&noted_core::label::LabelDef>) -> Style {
        let Some(rgb) = def
            .and_then(|d| d.color)
            .filter(|_| !self.no_color)
            .map(|c| c.rgb())
        else {
            return self.dim();
        };
        use Color::*;
        let palette = [
            (Red, [205, 0, 0]),
            (Green, [0, 205, 0]),
            (Yellow, [205, 205, 0]),
            (Blue, [0, 0, 238]),
            (Magenta, [205, 0, 205]),
            (Cyan, [0, 205, 205]),
            (LightRed, [255, 0, 0]),
            (LightGreen, [0, 255, 0]),
            (LightYellow, [255, 255, 0]),
            (LightBlue, [92, 92, 255]),
            (LightMagenta, [255, 0, 255]),
            (LightCyan, [0, 255, 255]),
        ];
        palette
            .into_iter()
            .min_by_key(|(_, candidate)| {
                rgb.iter()
                    .zip(candidate)
                    .map(|(&a, &b)| i32::from(a.abs_diff(b)).pow(2))
                    .sum::<i32>()
            })
            .map_or_else(|| self.dim(), |(colour, _)| self.color(colour))
    }
}
