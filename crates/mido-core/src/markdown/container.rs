//! The `:::` blocks of Docusaurus, VitePress and Pandoc, which pulldown-cmark does not know.
//! A pair of lines that names a kind of alert becomes one. Every other `:::` line is kept from
//! being read as a definition and shows as source.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::ops::Range;

use pulldown_cmark::{CowStr, Event, Parser, Tag};

use super::document::{Alert, BlockKind, plain_text};
use super::parse::{options, parse};

/// Stands in for the first colon of a `:::` line. It is one byte, so offsets hold, and a
/// control character, which is never drawn.
const HIDDEN_COLON: char = '\u{1a}';

/// How deep alerts nest before the rest shows as source. Each level draws a bar on every line
/// inside it, so a file of nothing but openings would take minutes.
const MAX_DEPTH: usize = 32;

#[derive(Debug, Clone, PartialEq)]
pub(super) enum Mark {
    Open { alert: Alert, title: Option<String> },
    Close,
}

/// A document's `:::` lines, ready for the parser.
pub(super) struct Containers<'a> {
    text: &'a str,
    /// What to parse: `text` with its `:::` lines changed and every offset in place.
    pub source: Cow<'a, str>,
    /// The lines that open and close an alert, by the offset of their colons. In `source`
    /// each is a rule, which ends a paragraph or a list above it as a container does.
    marks: BTreeMap<usize, Mark>,
}

impl<'a> Containers<'a> {
    pub fn find(text: &'a str) -> Self {
        let hidden = hide_containers(text);
        let marks = match &hidden {
            Cow::Owned(hidden) => pair(text, &literal(hidden)),
            Cow::Borrowed(_) => BTreeMap::new(),
        };
        let source = if marks.is_empty() {
            hidden
        } else {
            let mut out = String::with_capacity(text.len());
            for &at in marks.keys() {
                out.push_str(&hidden[out.len()..at]);
                out.push_str("***");
                out.push_str(&" ".repeat(line_at(text, at).len() - 3));
            }
            out.push_str(&hidden[out.len()..]);
            Cow::Owned(out)
        };
        Self {
            text,
            source,
            marks,
        }
    }

    pub fn is_empty(&self) -> bool {
        matches!(self.source, Cow::Borrowed(_))
    }

    pub fn mark(&self, at: usize) -> Option<&Mark> {
        self.marks.get(&at)
    }

    /// The event as the document has it, with the `:::` lines back in its text.
    pub fn show<'e>(&self, event: Event<'e>, range: &Range<usize>) -> Event<'e> {
        match event {
            Event::SoftBreak if self.beside(range) => Event::HardBreak,
            Event::Text(s) | Event::Html(s)
                if s.len() == range.len() && self.marks.range(range.clone()).next().is_some() =>
            {
                Event::Text(self.text[range.clone()].to_string().into())
            }
            event => show_containers(event),
        }
    }

    /// Whether the line before or after a line break is a `:::` line, so the two stay apart.
    fn beside(&self, range: &Range<usize>) -> bool {
        let before = self.source[..range.start].rsplit('\n').next();
        [before, Some(&self.source[range.end..])]
            .into_iter()
            .flatten()
            .any(|line| unprefixed(line).starts_with(HIDDEN_COLON))
    }
}

/// Hides the first colon of every `:::` line, which pulldown-cmark would read as the
/// definition of the paragraph above it. `show_containers` puts the colon back, and the text
/// comes back borrowed when there was nothing to hide.
pub(crate) fn hide_containers(text: &str) -> Cow<'_, str> {
    if !text.contains(":::") || text.contains(HIDDEN_COLON) {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len());
    let mut hidden = false;
    for line in text.split_inclusive('\n') {
        let rest = unprefixed(line);
        if rest.starts_with(":::") {
            out.push_str(&line[..line.len() - rest.len()]);
            out.push(HIDDEN_COLON);
            out.push_str(&rest[1..]);
            hidden = true;
        } else {
            out.push_str(line);
        }
    }
    if hidden {
        Cow::Owned(out)
    } else {
        Cow::Borrowed(text)
    }
}

pub(crate) fn show_containers(event: Event<'_>) -> Event<'_> {
    let show = |s: CowStr| s.replace(HIDDEN_COLON, ":").into();
    match event {
        Event::Text(s) => Event::Text(show(s)),
        Event::Code(s) => Event::Code(show(s)),
        Event::InlineMath(s) => Event::InlineMath(show(s)),
        Event::DisplayMath(s) => Event::DisplayMath(show(s)),
        Event::Html(s) => Event::Html(show(s)),
        Event::InlineHtml(s) => Event::InlineHtml(show(s)),
        event => event,
    }
}

/// The blocks whose text is not Markdown, where a `:::` line is only text.
fn literal(source: &str) -> Vec<Range<usize>> {
    Parser::new_ext(source, options())
        .into_offset_iter()
        .filter_map(|(event, range)| match event {
            Event::Start(Tag::CodeBlock(_) | Tag::HtmlBlock | Tag::MetadataBlock(_)) => Some(range),
            _ => None,
        })
        .collect()
}

/// Matches the lines that open a container with the ones that close it, and keeps the pairs
/// that name an alert. A closing line takes the nearest open container with as many colons,
/// or else the nearest one when that has fewer.
fn pair(text: &str, literal: &[Range<usize>]) -> BTreeMap<usize, Mark> {
    let mut marks = BTreeMap::new();
    let mut open: Vec<(usize, usize, Option<Mark>)> = Vec::new();
    let mut start = 0;
    for line in text.split_inclusive('\n') {
        let at = start + line.len() - unprefixed(line).len();
        start += line.len();
        let block = literal.partition_point(|r| r.start <= at);
        if block > 0 && literal[block - 1].end > at {
            continue;
        }
        let fence = line_at(text, at);
        if !fence.starts_with(":::") {
            // a container that starts on a list marker's line is left as source
            let nested = fence.trim_start_matches(|c| " \t>-+*.)0123456789".contains(c));
            let colons = colons(nested);
            if colons >= 3 && !nested[colons..].trim().is_empty() {
                open.push((at, colons, None));
            }
            continue;
        }
        let colons = colons(fence);
        let info = fence[colons..].trim();
        if !info.is_empty() {
            open.push((at, colons, admonition(info)));
            continue;
        }
        let same = open.iter().rposition(|(_, n, _)| *n == colons);
        let Some(i) = same.or_else(|| {
            let last = open.len().checked_sub(1)?;
            (open[last].1 < colons).then_some(last)
        }) else {
            continue;
        };
        if let Some((from, _, Some(mark))) = open.drain(i..).next() {
            marks.insert(from, mark);
            marks.insert(at, Mark::Close);
        }
    }
    let mut depth = 0;
    marks.retain(|_, mark| match mark {
        Mark::Open { .. } => {
            depth += 1;
            depth <= MAX_DEPTH
        }
        Mark::Close => {
            depth -= 1;
            depth < MAX_DEPTH
        }
    });
    marks
}

/// The alert a container's opening line asks for, from what follows the colons: a kind, then
/// a title as `[Title]` or plain text, then attributes in braces, which have no use here.
fn admonition(info: &str) -> Option<Mark> {
    let end = info
        .find(|c: char| !c.is_ascii_alphanumeric())
        .unwrap_or(info.len());
    let (kind, rest) = info.split_at(end);
    if !rest.is_empty() && !rest.starts_with([' ', '\t', '[', '{']) {
        return None;
    }
    let (alert, name) = match kind.to_ascii_lowercase().as_str() {
        "note" => (Alert::Note, None),
        "info" => (Alert::Note, Some("Info")),
        "details" => (Alert::Note, Some("Details")),
        "tip" => (Alert::Tip, None),
        "important" => (Alert::Important, None),
        "warning" => (Alert::Warning, None),
        "caution" => (Alert::Caution, None),
        "danger" => (Alert::Caution, Some("Danger")),
        _ => return None,
    };
    let mut title = rest.trim();
    if title.ends_with('}')
        && let Some(brace) = title.rfind('{')
    {
        title = title[..brace].trim_end();
    }
    if let Some(inner) = title.strip_prefix('[').and_then(|t| t.strip_suffix(']')) {
        title = inner.trim();
    }
    let title = if title.is_empty() {
        name.map(str::to_string)
    } else {
        Some(title_text(title))
    };
    Some(Mark::Open { alert, title })
}

/// A title without its Markdown marks. One that holds colons of its own stays as written, so
/// a line of nothing but openings cannot make this recurse.
fn title_text(title: &str) -> String {
    if title.contains(":::") {
        return title.to_string();
    }
    match parse(title).blocks.as_slice() {
        [block] => match &block.kind {
            BlockKind::Paragraph(content) => plain_text(content),
            _ => title.to_string(),
        },
        _ => title.to_string(),
    }
}

fn colons(line: &str) -> usize {
    line.bytes().take_while(|&b| b == b':').count()
}

/// The rest of the line from `at`, without its line ending.
fn line_at(text: &str, at: usize) -> &str {
    let line = text[at..].split('\n').next().unwrap_or_default();
    line.strip_suffix('\r').unwrap_or(line)
}

/// A line without its indent and quote marks.
fn unprefixed(line: &str) -> &str {
    line.trim_start_matches([' ', '\t', '>'])
}
