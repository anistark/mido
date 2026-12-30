use std::collections::{HashMap, HashSet};
use std::ops::Range;

use ratatui_core::style::{Modifier, Style};
use ratatui_core::text::{Line, Span};
use unicode_width::UnicodeWidthChar;

use super::badge::{self, BadgeText, Badges, Rgb};
use super::filetree::{self, FileTree};
use super::glyphs::GlyphTier;
use super::mermaid::{self, Kind, Look};
use super::syntax;
use super::theme::{ColorMode, Theme};
use super::tree::Tree;
use super::wrap::{LinkKind, LinkRef, LinkSpan, Piece, Wrapped, url_scheme, width, wrap};
use crate::markdown::{
    Alert, Alignment, Block, BlockKind, Definition, Document, Footnote, FrontMatter, Inline, List,
    Slugger, Table, plain_text, slug,
};

pub const MAX_IMAGE_ROWS: u32 = 40;
const MAX_LABEL_WIDTH: usize = 40;
const SHORT_COLUMN: usize = 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FrontMatterView {
    #[default]
    Collapsed,
    Expanded,
    Hidden,
}

#[derive(Debug, Clone, Default)]
pub struct ImageSizes {
    pub font: (u16, u16),
    pub sizes: HashMap<String, (u32, u32)>,
}

#[derive(Debug, Clone, Default)]
pub struct Options {
    pub front_matter: FrontMatterView,
    pub images: Option<ImageSizes>,
    pub badges: Badges,
    /// Folders folded shut in directory trees, each by the source offset of its line.
    pub folded: HashSet<usize>,
    /// The folder a directory tree lights its route to, by the same offset.
    pub tree_focus: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageSlot {
    pub line: usize,
    pub col: u16,
    pub cols: u16,
    pub rows: u16,
    pub url: String,
}

#[derive(Debug, Default)]
pub struct Layout {
    pub lines: Vec<Line<'static>>,
    pub sources: Vec<Option<usize>>,
    pub headings: Vec<Heading>,
    pub links: Vec<Link>,
    pub images: Vec<ImageSlot>,
    pub code: Vec<CodeBlock>,
}

/// A code block or diagram on the page: the lines it takes and its source, for copying.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodeBlock {
    pub lines: Range<usize>,
    pub lang: Option<String>,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Heading {
    pub level: u8,
    pub text: String,
    pub line: usize,
    pub slug: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    pub line: usize,
    pub start: u16,
    pub end: u16,
    pub url: String,
    pub kind: LinkKind,
}

impl Layout {
    pub fn line_for_source(&self, offset: usize) -> usize {
        self.sources
            .iter()
            .position(|s| s.is_some_and(|o| o >= offset))
            .unwrap_or(0)
    }

    pub fn line_for_anchor(&self, anchor: &str) -> Option<usize> {
        let wanted = slug(anchor);
        self.headings
            .iter()
            .find(|h| h.slug == wanted)
            .map(|h| h.line)
    }

    pub fn link_at(&self, line: usize, col: u16) -> Option<&Link> {
        self.links
            .iter()
            .find(|l| l.line == line && l.start <= col && col < l.end)
    }

    pub fn source_at(&self, line: usize) -> Option<usize> {
        self.sources.iter().skip(line).find_map(|s| *s)
    }

    pub fn plain_lines(&self) -> Vec<String> {
        self.lines
            .iter()
            .map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect())
            .collect()
    }
}

pub fn layout(doc: &Document, theme: &Theme, width: usize) -> Layout {
    layout_with(doc, theme, width, &Options::default())
}

pub fn layout_with(doc: &Document, theme: &Theme, width: usize, options: &Options) -> Layout {
    let mut r = Renderer {
        theme,
        options,
        width: width.max(4),
        out: Layout::default(),
        prefix: Vec::new(),
        first: None,
        base: theme.text(),
        list_depth: 0,
        tight: false,
        source: None,
        slugger: Slugger::default(),
        bare_links: false,
    };
    r.front_matter(doc.front_matter.as_ref());
    r.blocks(&doc.blocks);
    r.footnotes(&doc.footnotes);
    r.out
}

pub fn image_urls(doc: &Document) -> Vec<String> {
    let mut urls = Vec::new();
    collect_image_urls(&doc.blocks, &mut urls);
    urls
}

fn collect_image_urls(blocks: &[Block], urls: &mut Vec<String>) {
    for block in blocks {
        match &block.kind {
            BlockKind::Paragraph(content) => {
                if let Some((_, url)) = sole_image(content)
                    && !badge::is_badge(url)
                {
                    urls.push(url.to_string());
                }
            }
            BlockKind::BlockQuote { blocks, .. } => collect_image_urls(blocks, urls),
            BlockKind::List(list) => {
                for item in &list.items {
                    collect_image_urls(&item.blocks, urls);
                }
            }
            BlockKind::DefinitionList(defs) => {
                for def in defs {
                    for detail in &def.details {
                        collect_image_urls(detail, urls);
                    }
                }
            }
            _ => {}
        }
    }
}

fn sole_image(content: &[Inline]) -> Option<(&[Inline], &str)> {
    let mut found = None;
    for inline in content {
        match inline {
            Inline::Image { alt, url } if found.is_none() => {
                found = Some((alt.as_slice(), url.as_str()))
            }
            Inline::SoftBreak(_) | Inline::HardBreak(_) => {}
            Inline::Text(s) if s.trim().is_empty() => {}
            _ => return None,
        }
    }
    found
}

fn clip(text: &str, max: usize, ellipsis: &str) -> String {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if width(&text) <= max {
        return text;
    }
    let mut out = String::new();
    let mut used = 0;
    for ch in text.chars() {
        let cw = UnicodeWidthChar::width(ch).unwrap_or(0);
        if used + cw > max.saturating_sub(1) {
            break;
        }
        out.push(ch);
        used += cw;
    }
    out.push_str(ellipsis);
    out
}

fn sole_display_math(content: &[Inline]) -> Option<&str> {
    let mut found = None;
    for inline in content {
        match inline {
            Inline::Math {
                display: true,
                source,
            } if found.is_none() => found = Some(source.as_str()),
            Inline::SoftBreak(_) | Inline::HardBreak(_) => {}
            Inline::Text(s) if s.trim().is_empty() => {}
            _ => return None,
        }
    }
    found
}

struct Renderer<'a> {
    theme: &'a Theme,
    options: &'a Options,
    width: usize,
    out: Layout,
    prefix: Vec<Span<'static>>,
    first: Option<Vec<Span<'static>>>,
    base: Style,
    list_depth: usize,
    tight: bool,
    source: Option<usize>,
    slugger: Slugger,
    /// Set while a table too wide for the screen lays out its cells, so a
    /// link shows its text without the URL after it.
    bare_links: bool,
}

impl Renderer<'_> {
    fn avail(&self) -> usize {
        let used: usize = self.prefix.iter().map(|s| width(&s.content)).sum();
        self.width.saturating_sub(used).max(1)
    }

    fn emit(&mut self, spans: Vec<Span<'static>>) {
        self.emit_with(spans, Vec::new());
    }

    fn emit_line(&mut self, line: Wrapped) {
        if line.source.is_some() {
            self.source = line.source;
        }
        self.emit_with(line.spans, line.links);
    }

    fn emit_with(&mut self, spans: Vec<Span<'static>>, links: Vec<LinkSpan>) {
        let mut line = self.first.take().unwrap_or_else(|| self.prefix.clone());
        let offset: usize = line.iter().map(|s| width(&s.content)).sum();
        let number = self.out.lines.len();
        for l in links {
            self.out.links.push(Link {
                line: number,
                start: (l.start + offset) as u16,
                end: (l.end + offset) as u16,
                url: l.url,
                kind: l.kind,
            });
        }
        line.extend(spans);
        while line
            .last()
            .is_some_and(|s| s.content.trim().is_empty() && s.style.bg.is_none())
        {
            line.pop();
        }
        self.out.lines.push(Line::from(line));
        self.out.sources.push(self.source);
    }

    fn blank(&mut self) {
        self.emit(Vec::new());
    }

    fn push_prefix(&mut self, span: Span<'static>) {
        if let Some(first) = &mut self.first {
            first.push(span.clone());
        }
        self.prefix.push(span);
    }

    fn pop_prefix(&mut self) {
        if let Some(first) = &mut self.first {
            first.pop();
        }
        self.prefix.pop();
    }

    fn blocks(&mut self, blocks: &[Block]) {
        for (i, block) in blocks.iter().enumerate() {
            if i > 0 && !self.tight {
                self.blank();
                if matches!(block.kind, BlockKind::Heading { level: 1 | 2, .. }) {
                    self.blank();
                }
            }
            self.source = Some(block.span.start);
            self.block(block);
        }
    }

    fn block(&mut self, block: &Block) {
        match &block.kind {
            BlockKind::Heading { level, content } => self.heading(*level, content),
            BlockKind::Paragraph(content) => self.paragraph(content),
            BlockKind::CodeBlock {
                lang,
                code,
                line_starts,
            } => self.code_block(lang.as_deref(), code, line_starts),
            BlockKind::BlockQuote {
                alert,
                title,
                blocks,
            } => self.quote(*alert, title.as_deref(), blocks),
            BlockKind::List(list) => self.list(list),
            BlockKind::DefinitionList(defs) => self.definitions(defs),
            BlockKind::Table(table) => self.table(table),
            BlockKind::Rule => self.rule(),
            BlockKind::Html(html) => self.html(html),
        }
    }

    fn front_matter(&mut self, meta: Option<&FrontMatter>) {
        let Some(meta) = meta else { return };
        let accent = Style::new().fg(self.theme.accent);
        self.source = Some(0);
        match self.options.front_matter {
            FrontMatterView::Hidden => return,
            FrontMatterView::Collapsed => {
                let fields = meta.fields();
                let mut pieces = Vec::new();
                if fields.is_empty() {
                    pieces.push(Piece::text("front matter", self.theme.muted()));
                }
                for (i, (key, value)) in fields.iter().enumerate() {
                    if i > 0 {
                        pieces.push(Piece::text(" ", self.base));
                    }
                    self.label_pieces(key, Some(value), (None, None), None, &mut pieces);
                }
                let mut first = self.prefix.clone();
                first.push(Span::styled(self.theme.glyphs.collapsed, accent));
                self.first = Some(first);
                self.prefix.push(Span::raw("  "));
                for line in wrap(&pieces, self.avail()) {
                    self.emit_line(line);
                }
                self.first = None;
                self.prefix.pop();
            }
            FrontMatterView::Expanded => {
                self.emit(vec![
                    Span::styled(self.theme.glyphs.expanded, accent),
                    Span::styled("front matter", self.theme.muted()),
                ]);
                self.code_block(Some(meta.language()), &meta.text, &[]);
            }
        }
        self.blank();
    }

    fn heading(&mut self, level: u8, content: &[Inline]) {
        let text = plain_text(content);
        self.out.headings.push(Heading {
            level,
            slug: self.slugger.unique(&text),
            text,
            line: self.out.lines.len(),
        });
        let style = self.theme.heading(level);
        match level {
            1 if self.theme.mode == ColorMode::Mono => {
                for line in wrap(&self.inlines(content, style), self.avail()) {
                    self.emit_line(line);
                }
                let rule = self.theme.glyphs.heavy_rule.repeat(self.avail());
                self.emit(vec![Span::styled(rule, self.theme.rule())]);
            }
            1 => {
                let pieces = self.inlines(content, style);
                for mut line in wrap(&pieces, self.avail().saturating_sub(2).max(1)) {
                    let mut row = vec![Span::styled(" ", style)];
                    row.extend(line.spans);
                    row.push(Span::styled(" ", style));
                    for l in &mut line.links {
                        l.start += 1;
                        l.end += 1;
                    }
                    self.emit_with(row, line.links);
                }
            }
            2 => {
                let lines = wrap(&self.inlines(content, style), self.avail());
                let widest = lines
                    .iter()
                    .map(|l| l.spans.iter().map(|s| width(&s.content)).sum::<usize>())
                    .max()
                    .unwrap_or(1);
                for line in lines {
                    self.emit_line(line);
                }
                let rule = self.theme.glyphs.rule.repeat(widest.max(1));
                self.emit(vec![Span::styled(rule, self.theme.heading_rule())]);
            }
            _ => {
                let marker = format!("{} ", "#".repeat(level as usize));
                let indent = " ".repeat(marker.len());
                let mut first = self.prefix.clone();
                first.push(Span::styled(marker, self.theme.faint()));
                self.first = Some(first);
                self.prefix.push(Span::raw(indent));
                for line in wrap(&self.inlines(content, style), self.avail()) {
                    self.emit_line(line);
                }
                self.first = None;
                self.prefix.pop();
            }
        }
    }

    fn paragraph(&mut self, content: &[Inline]) {
        if let Some((alt, url)) = sole_image(content)
            && !badge::is_badge(url)
            && let Some((cols, rows)) = self.image_cells(url)
        {
            self.image(alt, url, cols, rows);
            return;
        }
        if let Some(source) = sole_display_math(content) {
            self.display_math(source);
            return;
        }
        let pieces = self.inlines(content, self.base);
        for line in wrap(&pieces, self.avail()) {
            self.emit_line(line);
        }
    }

    fn image_cells(&self, url: &str) -> Option<(u16, u16)> {
        let sizes = self.options.images.as_ref()?;
        let &(w, h) = sizes.sizes.get(url)?;
        let (fw, fh) = (sizes.font.0.max(1) as f64, sizes.font.1.max(1) as f64);
        let avail = self.avail() as f64;
        let (w, h) = (w.max(1) as f64, h.max(1) as f64);
        let mut scale: f64 = 1.0;
        if w / fw > avail {
            scale = avail * fw / w;
        }
        if (h * scale / fh).ceil() > MAX_IMAGE_ROWS as f64 {
            scale = MAX_IMAGE_ROWS as f64 * fh / h;
        }
        let cols = (w * scale / fw).ceil().min(avail).max(1.0) as u16;
        let rows = (h * scale / fh).ceil().clamp(1.0, MAX_IMAGE_ROWS as f64) as u16;
        Some((cols, rows))
    }

    fn image(&mut self, alt: &[Inline], url: &str, cols: u16, rows: u16) {
        let col: usize = self.prefix.iter().map(|s| width(&s.content)).sum();
        self.out.images.push(ImageSlot {
            line: self.out.lines.len(),
            col: col as u16,
            cols,
            rows,
            url: url.to_string(),
        });
        for _ in 0..rows {
            self.emit(Vec::new());
        }
        let caption = plain_text(alt);
        if !caption.trim().is_empty() {
            let pieces = [
                Piece::text(self.theme.glyphs.image, self.theme.accent()),
                Piece::text(caption, self.theme.faint().add_modifier(Modifier::ITALIC)),
            ];
            for line in wrap(&pieces, self.avail()) {
                self.emit_line(line);
            }
        }
    }

    fn display_math(&mut self, source: &str) {
        let style = self.theme.math();
        let fence = self.theme.faint();
        self.emit(vec![Span::styled("$$", fence)]);
        for line in source.lines().filter(|l| !l.trim().is_empty()) {
            let pieces = [Piece::text(
                format!("  {}", line.replace('\t', "    ")),
                style,
            )];
            for wrapped in wrap(&pieces, self.avail()) {
                self.emit_line(wrapped);
            }
        }
        self.emit(vec![Span::styled("$$", fence)]);
    }

    fn label_pieces(
        &self,
        label: &str,
        value: Option<&str>,
        colors: (Option<Rgb>, Option<Rgb>),
        link: Option<&LinkRef>,
        out: &mut Vec<Piece>,
    ) {
        let label = clip(label, MAX_LABEL_WIDTH, self.theme.glyphs.ellipsis);
        let value = value
            .map(|value| clip(value, MAX_LABEL_WIDTH, self.theme.glyphs.ellipsis))
            .filter(|value| !value.is_empty());
        if self.theme.mode == ColorMode::Mono {
            let text = match &value {
                Some(value) => format!("[{label}: {value}]"),
                None => format!("[{label}]"),
            };
            out.push(Piece::atomic(text, self.theme.muted()).with_link(link));
            return;
        }
        let label_style = colors
            .0
            .map_or_else(|| self.theme.label(), |rgb| self.theme.label_colored(rgb));
        let value_style = colors.1.map_or_else(
            || self.theme.label_value(),
            |rgb| self.theme.label_colored(rgb),
        );
        out.push(Piece::atomic(format!(" {label} "), label_style).with_link(link));
        if let Some(value) = value {
            out.push(Piece::atomic(format!(" {value} "), value_style).with_link(link));
        }
    }

    fn badge_text(&self, alt: &[Inline], url: &str) -> BadgeText {
        if let Some(text) = self.options.badges.get(url) {
            return text.clone();
        }
        let alt = plain_text(alt);
        let alt = alt.trim();
        let mut text = badge::from_url(url).unwrap_or_default();
        if text.label.is_empty() {
            text.label = if alt.is_empty() { "badge" } else { alt }.to_string();
        }
        text
    }

    /// Link text as one pill: a cap, the text on its band and a cap, with the
    /// mark before the last cap when the link leaves mido for a URL. The caps
    /// and the mark hold to the words beside them when a line wraps.
    fn link_pill(
        &self,
        content: &[Inline],
        style: Style,
        link: Option<&LinkRef>,
        out: &mut Vec<Piece>,
    ) {
        let glyphs = &self.theme.glyphs;
        let text = style.patch(self.theme.link_text());
        let banded = self.theme.mode != ColorMode::Mono;
        let cap = |glyph: &'static str| {
            Piece::atomic(glyph, style.patch(self.theme.link_cap(glyph))).with_link(link)
        };
        if banded {
            out.push(cap(glyphs.link_open));
        }
        self.push_inlines(content, text, link, out);
        let leaves = link.is_some_and(|l| l.kind == LinkKind::Url && url_scheme(&l.url).is_some());
        if leaves {
            let mark = text.remove_modifier(Modifier::UNDERLINED);
            out.push(Piece::atomic(glyphs.link_mark, mark).with_link(link));
        }
        if banded {
            out.push(cap(glyphs.link_close));
        }
    }

    fn inlines(&self, inlines: &[Inline], style: Style) -> Vec<Piece> {
        let mut out = Vec::new();
        self.push_inlines(inlines, style, None, &mut out);
        out
    }

    fn push_inlines(
        &self,
        inlines: &[Inline],
        style: Style,
        link: Option<&LinkRef>,
        out: &mut Vec<Piece>,
    ) {
        for inline in inlines {
            match inline {
                Inline::Text(s) => {
                    out.push(Piece::text(s.replace('\t', "    "), style).with_link(link))
                }
                Inline::Code(s) => {
                    let text = if self.theme.mode == ColorMode::Mono {
                        format!("`{s}`")
                    } else {
                        format!(" {s} ")
                    };
                    out.push(Piece::atomic(text, self.theme.code_inline()).with_link(link));
                }
                Inline::Math { display, source } => {
                    let source = source.replace(['\n', '\t'], " ");
                    let text = if *display {
                        format!("$${source}$$")
                    } else {
                        format!("${source}$")
                    };
                    out.push(Piece::atomic(text, self.theme.math()).with_link(link));
                }
                Inline::Emphasis(c) => {
                    self.push_inlines(c, style.add_modifier(Modifier::ITALIC), link, out)
                }
                Inline::Strong(c) => {
                    self.push_inlines(c, style.add_modifier(Modifier::BOLD), link, out)
                }
                Inline::Strikethrough(c) => {
                    self.push_inlines(c, style.add_modifier(Modifier::CROSSED_OUT), link, out)
                }
                Inline::Link { content, url, .. } => {
                    let target = LinkRef {
                        url: url.clone(),
                        kind: LinkKind::Url,
                    };
                    let target = Some(&target);
                    let badge_only =
                        sole_image(content).is_some_and(|(_, url)| badge::is_badge(url));
                    if badge_only {
                        self.push_inlines(content, style, target, out);
                    } else {
                        self.link_pill(content, style, target, out);
                    }
                    let show_url = !self.bare_links && !url.is_empty() && !badge_only;
                    if show_url && plain_text(content) != *url {
                        out.push(Piece::text(" ", style).with_link(target));
                        out.push(
                            Piece::text(format!("({url})"), self.theme.link_url())
                                .with_link(target),
                        );
                    }
                }
                Inline::WikiLink { target, content } => {
                    let target = LinkRef {
                        url: target.clone(),
                        kind: LinkKind::Wiki,
                    };
                    self.link_pill(content, style, Some(&target), out);
                }
                Inline::Image { alt, url } if badge::is_badge(url) => {
                    let text = self.badge_text(alt, url);
                    self.label_pieces(
                        &text.label,
                        text.value.as_deref(),
                        (text.label_color, text.color),
                        link,
                        out,
                    );
                }
                Inline::Image { alt, url } => {
                    out.push(
                        Piece::text(self.theme.glyphs.image, self.theme.accent()).with_link(link),
                    );
                    self.push_inlines(alt, style.add_modifier(Modifier::ITALIC), link, out);
                    out.push(
                        Piece::text(format!(" ({url})"), self.theme.link_url()).with_link(link),
                    );
                }
                Inline::FootnoteRef(label) => {
                    let piece = Piece::atomic(
                        footnote_label(label, self.theme.glyphs.superscript),
                        self.theme.footnote(),
                    );
                    out.push(match link {
                        Some(_) => piece.with_link(link),
                        None => piece.linked_as(label, LinkKind::Footnote),
                    });
                }
                Inline::Html(s) => {
                    out.push(Piece::text(s.clone(), self.theme.faint()).with_link(link))
                }
                Inline::SoftBreak(at) => {
                    out.push(Piece::text(" ", style).with_link(link));
                    out.push(Piece::Source(*at));
                }
                Inline::HardBreak(at) => {
                    out.push(Piece::Break);
                    out.push(Piece::Source(*at));
                }
            }
        }
    }

    fn code_block(&mut self, lang: Option<&str>, code: &str, line_starts: &[usize]) {
        let start = self.out.lines.len();
        self.code_lines(lang, code, line_starts);
        self.out.code.push(CodeBlock {
            lines: start..self.out.lines.len(),
            lang: lang.map(str::to_string),
            text: code.to_string(),
        });
    }

    fn code_lines(&mut self, lang: Option<&str>, code: &str, line_starts: &[usize]) {
        let code = code.replace('\t', "    ");
        let inner = self.avail().saturating_sub(2).max(1);
        if lang == Some("mermaid")
            && let Some(drawing) =
                mermaid::render(&code, inner.saturating_sub(8), self.diagram_look())
            && drawing.width() + 8 <= inner
        {
            self.diagram(&drawing, inner);
            return;
        }
        if matches!(
            lang,
            None | Some("text" | "txt" | "plain" | "plaintext" | "tree")
        ) && let Some(tree) = filetree::parse(&code)
        {
            self.file_tree(&tree, line_starts, inner);
            return;
        }
        let block_style = self.theme.code_block();
        let mut lines = lang
            .and_then(|l| syntax::highlight(l, &code, self.theme))
            .unwrap_or_else(|| {
                code.lines()
                    .map(|l| vec![Span::styled(l.to_string(), block_style)])
                    .collect()
            });
        if lines.is_empty() {
            lines.push(Vec::new());
        }
        for (i, mut spans) in lines.into_iter().enumerate() {
            if let Some(&at) = line_starts.get(i) {
                self.source = Some(at);
            }
            for span in spans.iter_mut() {
                span.style = span.style.bg(self.theme.code_bg);
            }
            self.code_row(spans, inner, lang.filter(|_| i == 0));
        }
    }

    /// One row of a code block: the bar, the spans clipped to `inner`, then the label at the
    /// right edge when there is room for it.
    fn code_row(&mut self, spans: Vec<Span<'static>>, inner: usize, label: Option<&str>) {
        self.code_row_with(spans, inner, label, None);
    }

    fn code_row_with(
        &mut self,
        spans: Vec<Span<'static>>,
        inner: usize,
        label: Option<&str>,
        link: Option<LinkSpan>,
    ) {
        let block_style = self.theme.code_block();
        let w: usize = spans.iter().map(|s| width(&s.content)).sum();
        let bar = width(self.theme.glyphs.bar);
        let links = link
            .map(|l| LinkSpan {
                start: l.start + bar,
                end: l.end.min(inner) + bar,
                ..l
            })
            .filter(|l| l.end > l.start)
            .into_iter()
            .collect();
        let mut row = vec![Span::styled(
            self.theme.glyphs.bar,
            self.theme.code_border(),
        )];
        if w > inner {
            row.extend(truncate(spans, inner - 1));
            row.push(Span::styled(
                self.theme.glyphs.ellipsis,
                self.theme.faint().bg(self.theme.code_bg),
            ));
        } else {
            row.extend(spans);
            let mut pad = inner - w;
            if let Some(label) = label
                && pad >= width(label) + 2
            {
                row.push(Span::styled(" ".repeat(pad - width(label)), block_style));
                row.push(Span::styled(
                    label.to_string(),
                    self.theme.faint().bg(self.theme.code_bg),
                ));
                pad = 0;
            }
            if pad > 0 {
                row.push(Span::styled(" ".repeat(pad), block_style));
            }
        }
        self.emit_with(row, links);
    }

    /// A directory tree, drawn with the rows the panels use: the same connectors, a fold
    /// marker on a folder, closed when the tree does not list what is inside, and a station
    /// on a file.
    fn file_tree(&mut self, tree: &FileTree, line_starts: &[usize], inner: usize) {
        let bg = self.theme.code_bg;
        let glyphs = self.theme.glyphs;
        let hidden = usize::from(tree.rootless);
        let depths: Vec<usize> = std::iter::repeat_n(0, hidden)
            .chain(tree.nodes.iter().map(|n| n.depth + hidden))
            .collect();
        let offset = |index: usize| {
            let node = tree.nodes.get(index.checked_sub(hidden)?)?;
            line_starts.get(node.line).copied()
        };
        let indices = 0..depths.len();
        let collapsed: HashSet<usize> = indices
            .clone()
            .filter(|&i| offset(i).is_some_and(|at| self.options.folded.contains(&at)))
            .collect();
        let focus = self.options.tree_focus;
        let active = focus.and_then(|at| indices.clone().find(|&i| offset(i) == Some(at)));
        let rows = Tree::from_depths(depths).rows(&collapsed, &glyphs, active);
        let rows = &rows[hidden..];
        let name_end = |row: &super::tree::Row| {
            width(&row.prefix) + width(row.marker) + width(&tree.nodes[row.index - hidden].name)
        };
        let note_at = rows.iter().map(name_end).max().unwrap_or(0) + 2;
        for (i, row) in rows.iter().enumerate() {
            let node = &tree.nodes[row.index - hidden];
            if let Some(&at) = line_starts.get(node.line) {
                self.source = Some(at);
            }
            let folder = row.has_children || node.name.ends_with('/');
            let (marker, marker_style, name_style) = if folder {
                (
                    if row.has_children && !row.collapsed {
                        glyphs.expanded
                    } else {
                        glyphs.collapsed
                    },
                    self.theme.muted(),
                    self.theme.muted().add_modifier(Modifier::BOLD),
                )
            } else {
                (glyphs.station_ahead, self.theme.faint(), self.theme.text())
            };
            let quiet = self.theme.faint().bg(bg);
            let mut spans =
                super::tree::guides(&row.prefix, row.route, quiet, self.theme.accent().bg(bg));
            let start = width(&row.prefix);
            let fold = offset(row.index)
                .filter(|_| row.has_children)
                .map(|at| LinkSpan {
                    start,
                    end: start + width(marker) + width(&node.name),
                    url: at.to_string(),
                    kind: LinkKind::Fold,
                });
            spans.push(Span::styled(marker, marker_style.bg(bg)));
            spans.push(Span::styled(node.name.clone(), name_style.bg(bg)));
            if let Some(note) = &node.note {
                let gap = note_at - name_end(row);
                spans.push(Span::styled(" ".repeat(gap), self.theme.code_block()));
                spans.push(Span::styled(note.clone(), self.theme.faint().bg(bg)));
            }
            self.code_row_with(spans, inner, (i == 0).then_some("tree"), fold);
        }
        if let Some((line, text)) = &tree.summary {
            if let Some(&at) = line_starts.get(*line) {
                self.source = Some(at);
            }
            self.code_row(Vec::new(), inner, None);
            let spans = vec![Span::styled(text.clone(), self.theme.faint().bg(bg))];
            self.code_row(spans, inner, None);
        }
    }

    fn diagram_look(&self) -> Look {
        let glyphs = &self.theme.glyphs;
        if glyphs.tier == GlyphTier::Ascii {
            Look::Ascii
        } else if self.theme.mode == ColorMode::Mono {
            Look::Lines
        } else {
            Look::Tiles {
                top: glyphs.tile_top,
                bottom: glyphs.tile_bottom,
            }
        }
    }

    fn diagram(&mut self, drawing: &mermaid::Drawing, inner: usize) {
        let bg = self.theme.code_bg;
        let block_style = self.theme.code_block();
        let style = |kind: Kind| match kind {
            Kind::Text => self.theme.text().bg(bg),
            Kind::Border => self.theme.muted().bg(bg),
            Kind::Edge | Kind::ChoiceEdge => self.theme.accent().bg(bg),
            Kind::Line => self.theme.faint().bg(bg),
            Kind::Label => self.theme.muted().bg(bg).add_modifier(Modifier::ITALIC),
            Kind::Node => self.theme.node().add_modifier(Modifier::BOLD),
            Kind::Member => self.theme.node(),
            Kind::NodeRule => self.theme.node_rule(),
            Kind::NodeEdge => self.theme.node_edge().bg(bg),
            Kind::Choice => self.theme.status_chip(),
        };
        let rows: Vec<Vec<Span<'static>>> = std::iter::once(Vec::new())
            .chain(drawing.rows.iter().map(|runs| {
                runs.iter()
                    .map(|(kind, text)| Span::styled(text.clone(), style(*kind)))
                    .collect()
            }))
            .chain(std::iter::once(Vec::new()))
            .collect();
        for (i, spans) in rows.into_iter().enumerate() {
            let used: usize = spans.iter().map(|s| width(&s.content)).sum();
            let mut row = vec![
                Span::styled(self.theme.glyphs.bar, self.theme.code_border()),
                Span::styled(" ", block_style),
            ];
            row.extend(spans);
            let mut pad = inner.saturating_sub(used + 1);
            if i == 0 && pad >= 9 {
                row.push(Span::styled(" ".repeat(pad - 7), block_style));
                row.push(Span::styled("mermaid", self.theme.faint().bg(bg)));
                pad = 0;
            }
            if pad > 0 {
                row.push(Span::styled(" ".repeat(pad), block_style));
            }
            self.emit(row);
        }
    }

    fn quote(&mut self, alert: Option<Alert>, title: Option<&str>, blocks: &[Block]) {
        let base = self.base;
        let tight = self.tight;
        match alert {
            Some(kind) => {
                self.push_prefix(Span::styled(
                    self.theme.glyphs.bar,
                    self.theme.alert_bar(kind),
                ));
                let icon = self.theme.glyphs.alert(kind);
                let label = title.unwrap_or(kind.label());
                let heading = Piece::text(format!("{icon} {label}"), self.theme.alert_title(kind));
                for line in wrap(&[heading], self.avail()) {
                    self.emit_line(line);
                }
                self.base = self.theme.text();
            }
            None => {
                self.push_prefix(Span::styled(self.theme.glyphs.bar, self.theme.quote_bar()));
                self.base = self.theme.quote();
            }
        }
        self.tight = false;
        self.blocks(blocks);
        self.tight = tight;
        self.base = base;
        self.pop_prefix();
    }

    fn definitions(&mut self, defs: &[Definition]) {
        for (i, def) in defs.iter().enumerate() {
            if i > 0 {
                self.blank();
            }
            let term = self.inlines(&def.term, self.base.add_modifier(Modifier::BOLD));
            for line in wrap(&term, self.avail()) {
                self.emit_line(line);
            }
            for detail in &def.details {
                self.push_prefix(Span::raw("    "));
                self.blocks(detail);
                self.pop_prefix();
            }
        }
    }

    fn list(&mut self, list: &List) {
        let depth = self.list_depth;
        let tight = self.tight;
        self.list_depth += 1;
        self.tight = list.tight;
        let last = list
            .start
            .map(|s| s + list.items.len().saturating_sub(1) as u64);
        let num_width = last.map(|n| n.to_string().len() + 1).unwrap_or(0);
        for (i, item) in list.items.iter().enumerate() {
            if i > 0 && !list.tight {
                self.blank();
            }
            let marker = match (item.task, list.start) {
                (Some(true), _) => self.theme.glyphs.task_done.to_string(),
                (Some(false), _) => self.theme.glyphs.task_open.to_string(),
                (None, Some(start)) => format!("{:>num_width$} ", format!("{}.", start + i as u64)),
                (None, None) => format!("{} ", self.theme.glyphs.bullet(depth)),
            };
            let indent = " ".repeat(width(&marker));
            let marker_style = if item.task == Some(true) {
                self.theme.faint()
            } else {
                self.theme.list_marker_at(depth)
            };
            let mut first = self.prefix.clone();
            first.push(Span::styled(marker, marker_style));
            self.first = Some(first);
            self.prefix.push(Span::raw(indent));
            let base = self.base;
            if item.task == Some(true) {
                self.base = self.theme.muted();
            }
            if item.blocks.is_empty() {
                self.emit(Vec::new());
            } else {
                self.blocks(&item.blocks);
            }
            self.base = base;
            self.first = None;
            self.prefix.pop();
        }
        self.tight = tight;
        self.list_depth = depth;
    }

    fn table(&mut self, table: &Table) {
        let ncols = table
            .header
            .len()
            .max(table.rows.iter().map(Vec::len).max().unwrap_or(0));
        if ncols == 0 {
            return;
        }
        let to_pieces = |r: &Renderer, cells: &[Vec<Inline>], style: Style| -> Vec<Vec<Piece>> {
            (0..ncols)
                .map(|c| {
                    cells
                        .get(c)
                        .map(|cell| r.inlines(cell, style))
                        .unwrap_or_default()
                })
                .collect()
        };
        let cells = |r: &Renderer| -> (Vec<Vec<Piece>>, Vec<Vec<Vec<Piece>>>) {
            let header = to_pieces(r, &table.header, r.theme.table_header());
            let rows = table
                .rows
                .iter()
                .map(|row| to_pieces(r, row, r.base))
                .collect();
            (header, rows)
        };
        let measure = |header: &[Vec<Piece>], rows: &[Vec<Vec<Piece>>]| {
            let mut max_w = vec![1usize; ncols];
            let mut wish = vec![1usize; ncols];
            let mut min_w = vec![1usize; ncols];
            for row in std::iter::once(header).chain(rows.iter().map(Vec::as_slice)) {
                for (c, cell) in row.iter().enumerate() {
                    max_w[c] = max_w[c].max(pieces_width(cell));
                    wish[c] = wish[c].max(pieces_wish_width(cell));
                    min_w[c] = min_w[c].max(pieces_min_width(cell));
                }
            }
            (max_w, wish, min_w)
        };
        let inner = self.avail().saturating_sub(3 * ncols + 1);
        let (mut header, mut rows) = cells(self);
        let (mut max_w, mut wish, mut min_w) = measure(&header, &rows);
        if max_w.iter().sum::<usize>() > inner {
            self.bare_links = true;
            (header, rows) = cells(self);
            (max_w, wish, min_w) = measure(&header, &rows);
            self.bare_links = false;
        }
        let widths = column_widths(&max_w, &wish, &min_w, inner);

        let border = self.theme.table_border();
        let rule = |l: &str, fill: &str, m: &str, r: &str| -> Vec<Span<'static>> {
            let mut s = String::from(l);
            for (c, w) in widths.iter().enumerate() {
                if c > 0 {
                    s.push_str(m);
                }
                s.push_str(&fill.repeat(w + 2));
            }
            s.push_str(r);
            vec![Span::styled(s, border)]
        };
        let glyphs = self.theme.glyphs.table;
        let [l, f, m, r] = glyphs.top;
        let top = rule(l, f, m, r);
        let [l, f, m, r] = glyphs.header;
        let mid = rule(l, f, m, r);
        let [l, f, m, r] = glyphs.bottom;
        let bottom = rule(l, f, m, r);

        self.emit(top);
        self.table_row(
            &header,
            &widths,
            &table.alignments,
            Some(self.theme.table_band()),
        );
        self.emit(mid);
        for (i, row) in rows.iter().enumerate() {
            if i > 0 {
                self.table_gap(&widths);
            }
            self.table_row(row, &widths, &table.alignments, None);
        }
        self.emit(bottom);
    }

    fn table_row(
        &mut self,
        cells: &[Vec<Piece>],
        widths: &[usize],
        aligns: &[Alignment],
        band: Option<Style>,
    ) {
        let border = self.theme.table_border();
        let wrapped: Vec<Vec<Wrapped>> = cells
            .iter()
            .zip(widths)
            .map(|(cell, w)| wrap(cell, *w))
            .collect();
        let height = wrapped.iter().map(Vec::len).max().unwrap_or(0).max(1);
        for i in 0..height {
            let vertical = self.theme.glyphs.table.vertical;
            let mut spans = vec![Span::styled(vertical, border)];
            let mut links: Vec<LinkSpan> = Vec::new();
            let mut col = 1;
            for (c, w) in widths.iter().enumerate() {
                let line = wrapped[c].get(i);
                let used = line
                    .map(|l| l.spans.iter().map(|s| width(&s.content)).sum())
                    .unwrap_or(0);
                let pad = w.saturating_sub(used);
                let (left, right) = match aligns.get(c).copied().unwrap_or_default() {
                    Alignment::Left => (0, pad),
                    Alignment::Right => (pad, 0),
                    Alignment::Center => (pad / 2, pad - pad / 2),
                };
                spans.push(Span::raw(" ".repeat(left + 1)));
                col += left + 1;
                if let Some(line) = line {
                    spans.extend(line.spans.iter().cloned());
                    links.extend(line.links.iter().map(|l| LinkSpan {
                        start: l.start + col,
                        end: l.end + col,
                        url: l.url.clone(),
                        kind: l.kind,
                    }));
                }
                col += used;
                spans.push(Span::raw(" ".repeat(right + 1)));
                col += right + 1;
                spans.push(Span::styled(vertical, border));
                col += 1;
            }
            if let Some(band) = band {
                for span in spans.iter_mut().filter(|s| s.style.bg.is_none()) {
                    span.style = span.style.patch(band);
                }
            }
            self.emit_with(spans, links);
        }
    }

    fn table_gap(&mut self, widths: &[usize]) {
        let border = self.theme.table_border();
        let vertical = self.theme.glyphs.table.vertical;
        let mut spans = vec![Span::styled(vertical, border)];
        for w in widths {
            spans.push(Span::raw(" ".repeat(w + 2)));
            spans.push(Span::styled(vertical, border));
        }
        self.emit(spans);
    }

    fn rule(&mut self) {
        let line = self.theme.glyphs.rule.repeat(self.avail());
        self.emit(vec![Span::styled(line, self.theme.rule())]);
    }

    fn html(&mut self, html: &str) {
        let style = self.theme.faint();
        let mut pieces = Vec::new();
        for (i, line) in html.lines().enumerate() {
            if i > 0 {
                pieces.push(Piece::Break);
            }
            pieces.push(Piece::text(line.replace('\t', "    "), style));
        }
        for line in wrap(&pieces, self.avail()) {
            self.emit_line(line);
        }
    }

    fn footnotes(&mut self, footnotes: &[Footnote]) {
        if footnotes.is_empty() {
            return;
        }
        self.source = None;
        self.blank();
        self.rule();
        for note in footnotes {
            self.blank();
            let marker = format!(
                "{} ",
                footnote_label(&note.label, self.theme.glyphs.superscript)
            );
            let indent = " ".repeat(width(&marker));
            let mut first = self.prefix.clone();
            first.push(Span::styled(marker, self.theme.footnote()));
            self.first = Some(first);
            self.prefix.push(Span::raw(indent));
            let base = self.base;
            self.base = self.theme.muted();
            self.blocks(&note.blocks);
            self.base = base;
            self.first = None;
            self.prefix.pop();
        }
    }
}

/// Fits columns into `inner` cells the way a browser lays out a table,
/// except that a column no wider than `SHORT_COLUMN` keeps its cells on one
/// line while that leaves every other column `SHORT_COLUMN` cells or all it
/// asks for, and that the columns grow toward `wish` before any grows toward
/// its full `max_w`. A table narrower than its words takes from the widest
/// column first.
fn column_widths(max_w: &[usize], wish: &[usize], min_w: &[usize], inner: usize) -> Vec<usize> {
    let ncols = max_w.len();
    if max_w.iter().sum::<usize>() <= inner {
        return max_w.to_vec();
    }
    let grow = |widths: &mut [usize], cols: &[usize], spare: usize| {
        let left = share(widths, wish, cols, spare);
        share(widths, max_w, cols, left);
    };
    let short: Vec<bool> = max_w.iter().map(|&w| w <= SHORT_COLUMN).collect();
    let floor = |c: usize| if short[c] { max_w[c] } else { min_w[c] };
    let all: Vec<usize> = (0..ncols).collect();
    let rest: Vec<usize> = all.iter().copied().filter(|&c| !short[c]).collect();
    let pinned = (0..ncols).map(floor).sum::<usize>();
    let mut widths = min_w.to_vec();
    let kept: usize = all.iter().filter(|&&c| short[c]).map(|&c| max_w[c]).sum();
    let fair: usize = rest.iter().map(|&c| max_w[c].min(SHORT_COLUMN)).sum();
    if !rest.is_empty() && pinned <= inner && kept + fair <= inner {
        for (c, w) in widths.iter_mut().enumerate() {
            *w = floor(c);
        }
        grow(&mut widths, &rest, inner - pinned);
        return widths;
    }
    let least = min_w.iter().sum::<usize>();
    if least <= inner {
        grow(&mut widths, &all, inner - least);
        return widths;
    }
    let mut excess = least - inner;
    while excess > 0 {
        let widest = (0..ncols)
            .filter(|&c| widths[c] > 1)
            .max_by_key(|&c| (widths[c], !short[c]));
        let Some(c) = widest else {
            break;
        };
        widths[c] -= 1;
        excess -= 1;
    }
    widths
}

/// Hands `spare` cells to `cols` in proportion to how far each is below its
/// `goal`, the way a browser grows auto-sized columns, and returns the cells
/// no column had room for.
fn share(widths: &mut [usize], goal: &[usize], cols: &[usize], spare: usize) -> usize {
    let room = |c: usize, widths: &[usize]| goal[c].saturating_sub(widths[c]);
    let total: usize = cols.iter().map(|&c| room(c, widths)).sum();
    if total == 0 {
        return spare;
    }
    let left = spare.saturating_sub(total);
    let spare = spare.min(total);
    let mut given = 0;
    let mut remainders = Vec::with_capacity(cols.len());
    for &c in cols {
        let part = room(c, widths) * spare;
        widths[c] += part / total;
        given += part / total;
        remainders.push((part % total, c));
    }
    remainders.sort_by_key(|&(r, _)| std::cmp::Reverse(r));
    for &(_, c) in remainders.iter().take(spare - given) {
        widths[c] += 1;
    }
    left
}

fn pieces_width(pieces: &[Piece]) -> usize {
    pieces
        .iter()
        .map(|p| match p {
            Piece::Text { text, .. } => width(text),
            Piece::Break | Piece::Source(_) => 0,
        })
        .sum()
}

/// What a cell asks for when its table is too wide for the screen. A word too
/// long for a short column, a URL as a rule, is skimmed and not read, so it
/// counts for half its length and the prose beside it gets the larger share.
fn pieces_wish_width(pieces: &[Piece]) -> usize {
    let long: usize = pieces
        .iter()
        .map(|p| match p {
            Piece::Text {
                text,
                atomic: false,
                ..
            } => text
                .split(' ')
                .map(width)
                .filter(|&w| w > SHORT_COLUMN)
                .sum(),
            _ => 0,
        })
        .sum();
    pieces_width(pieces) - long / 2
}

/// The widest word a cell keeps whole. A word too long for a short column
/// breaks where the column ends, so it does not hold the column open.
fn pieces_min_width(pieces: &[Piece]) -> usize {
    let mut min = 0;
    let (mut word, mut solid) = (0, 0);
    let mut end = |word: &mut usize, solid: &mut usize| {
        min = min.max(if *word <= SHORT_COLUMN { *word } else { *solid });
        (*word, *solid) = (0, 0);
    };
    for piece in pieces {
        match piece {
            Piece::Text {
                text, atomic: true, ..
            } => {
                word += width(text);
                solid = solid.max(width(text));
            }
            Piece::Text { text, .. } => {
                for (i, part) in text.split(' ').enumerate() {
                    if i > 0 {
                        end(&mut word, &mut solid);
                    }
                    word += width(part);
                }
            }
            Piece::Break | Piece::Source(_) => end(&mut word, &mut solid),
        }
    }
    end(&mut word, &mut solid);
    min
}

fn truncate(spans: Vec<Span<'static>>, max: usize) -> Vec<Span<'static>> {
    let mut out = Vec::new();
    let mut used = 0;
    for span in spans {
        let w = width(&span.content);
        if used + w <= max {
            used += w;
            out.push(span);
            continue;
        }
        let mut text = String::new();
        for ch in span.content.chars() {
            let cw = UnicodeWidthChar::width(ch).unwrap_or(0);
            if used + cw > max {
                break;
            }
            used += cw;
            text.push(ch);
        }
        if !text.is_empty() {
            out.push(Span::styled(text, span.style));
        }
        break;
    }
    out
}

pub fn footnote_label(label: &str, superscript: bool) -> String {
    const SUPERSCRIPT: [char; 10] = ['⁰', '¹', '²', '³', '⁴', '⁵', '⁶', '⁷', '⁸', '⁹'];
    if superscript && !label.is_empty() && label.bytes().all(|b| b.is_ascii_digit()) {
        label
            .bytes()
            .map(|b| SUPERSCRIPT[(b - b'0') as usize])
            .collect()
    } else {
        format!("[{label}]")
    }
}

#[cfg(test)]
mod tests {
    use super::{column_widths, footnote_label};

    fn plain_widths(max_w: &[usize], min_w: &[usize], inner: usize) -> Vec<usize> {
        column_widths(max_w, max_w, min_w, inner)
    }

    #[test]
    fn numeric_footnotes_become_superscripts() {
        assert_eq!(footnote_label("1", true), "¹");
        assert_eq!(footnote_label("12", true), "¹²");
        assert_eq!(footnote_label("note", true), "[note]");
        assert_eq!(footnote_label("1", false), "[1]");
    }

    #[test]
    fn columns_that_fit_keep_their_natural_width() {
        assert_eq!(plain_widths(&[10, 30], &[5, 8], 60), [10, 30]);
    }

    #[test]
    fn short_columns_stay_on_one_line_and_the_prose_column_takes_the_rest() {
        assert_eq!(
            plain_widths(&[16, 5, 22, 160], &[16, 5, 22, 33], 87),
            [16, 5, 22, 44]
        );
        assert_eq!(plain_widths(&[11, 11, 90], &[6, 5, 18], 50), [11, 11, 28]);
    }

    #[test]
    fn long_columns_grow_in_proportion_to_their_room() {
        assert_eq!(
            plain_widths(&[32, 57, 11, 95], &[9, 12, 6, 18], 87),
            [15, 23, 11, 38]
        );
    }

    #[test]
    fn short_columns_wrap_before_a_long_one_drops_below_its_longest_word() {
        assert_eq!(plain_widths(&[18, 60], &[4, 30], 40), [6, 34]);
    }

    #[test]
    fn a_table_wider_than_its_words_shrinks_the_long_columns_first() {
        assert_eq!(
            plain_widths(&[18, 5, 22, 160], &[18, 5, 22, 33], 57),
            [18, 5, 17, 17]
        );
    }

    #[test]
    fn short_columns_wrap_when_they_would_starve_the_long_ones() {
        assert_eq!(
            plain_widths(&[11, 10, 108, 18, 28], &[6, 10, 8, 7, 14], 70),
            [7, 10, 27, 9, 17]
        );
        assert_eq!(
            plain_widths(&[11, 10, 108, 18, 28], &[6, 10, 8, 7, 14], 79),
            [11, 10, 24, 18, 16]
        );
    }

    #[test]
    fn a_table_narrower_than_its_words_takes_from_the_widest_column() {
        assert_eq!(
            plain_widths(&[11, 10, 108, 18, 28, 11], &[6, 10, 8, 7, 14, 11], 41),
            [6, 7, 7, 7, 7, 7]
        );
    }

    #[test]
    fn a_column_of_links_yields_room_to_a_column_of_prose() {
        assert_eq!(
            column_widths(&[108, 145], &[108, 83], &[8, 11], 64),
            [34, 30]
        );
        assert_eq!(
            column_widths(&[10, 145], &[10, 83], &[8, 11], 120),
            [10, 110]
        );
    }
}
