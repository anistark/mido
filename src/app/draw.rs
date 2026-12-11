use ratatui::Frame;
use ratatui::buffer::Buffer;
use ratatui::layout::{Position, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{
    Block, Clear, List, ListItem, ListState, Paragraph, Scrollbar, ScrollbarOrientation,
    ScrollbarState, StatefulWidget, Widget,
};
use ratatui_image::sliced::{SignedPosition, SlicedImage};

use super::editing::Prompt;
use super::keys::{self, Action};
use super::outline::{Route, Row};
use super::{App, Focus, Mode, Panel};
use crate::markdown::Document;
use crate::render::layout::{footnote_label, layout};
use crate::render::theme::ColorMode;
use crate::render::wrap::{LinkKind, Piece, width, wrap};

const MIN_CONTENT_AUTO: u16 = 60;
const MIN_CONTENT_FORCED: u16 = 40;

impl App {
    pub fn draw(&mut self, frame: &mut Frame) {
        if let Some(cursor) = self.draw_frame(frame)
            && self.mode == Mode::View
            && self.focus == Focus::Editor
        {
            frame.set_cursor_position(cursor);
        }
    }

    fn draw_frame(&mut self, frame: &mut Frame) -> Option<Position> {
        let area = frame.area();
        if area.height < 2 || area.width < 8 {
            return None;
        }
        let body = Rect {
            height: area.height - 1,
            ..area
        };
        let status_area = Rect {
            y: area.y + area.height - 1,
            height: 1,
            ..area
        };
        if self.layout_width == 0 {
            self.ensure_layout(self.content_width(body.width));
        }
        let (files_area, outline_area, content_area) = self.plan_panels(body);
        self.files.area = files_area;
        self.outline.area = outline_area;
        if (self.focus == Focus::Files && files_area.is_none())
            || (self.focus == Focus::Outline && outline_area.is_none())
        {
            self.focus = Focus::Content;
        }
        let buf = frame.buffer_mut();
        if self.theme.paints_background() {
            buf.set_style(area, self.theme.background());
        }
        let mut cursor = None;
        if self.edit.is_some() {
            let split = self.split_areas(content_area);
            self.preview_area = split.preview;
            if split.preview.is_none() && self.focus == Focus::Content {
                self.focus = Focus::Editor;
            }
            if split.preview.is_some() {
                self.follow_preview();
            }
            let editor_area = self.measure(split.editor);
            if let Some(session) = &mut self.edit {
                cursor = session.render(editor_area, buf, &self.theme);
            }
            if let Some(preview) = split.preview {
                self.follow_editor();
                self.draw_document(buf, preview, preview);
            }
            if let Some(divider) = split.divider {
                self.draw_divider(buf, divider);
            }
        } else {
            self.preview_area = None;
            let scrollbar = Rect {
                x: body.x,
                width: body.width,
                ..content_area
            };
            self.draw_document(buf, content_area, scrollbar);
        }

        if let Some(panel) = files_area {
            self.draw_files(buf, panel);
        }
        if let Some(panel) = outline_area {
            self.draw_outline(buf, panel);
        }
        if self.edit.is_some() {
            self.draw_edit_status(buf, status_area);
        } else {
            self.draw_status(buf, status_area);
        }
        match self.mode {
            Mode::Help => self.draw_help(buf, body),
            Mode::Toc => self.draw_toc(buf, area),
            Mode::Finder => self.draw_finder(buf, area),
            Mode::Grep => self.draw_grep(buf, area),
            Mode::Footnote => self.draw_footnote(buf, area),
            Mode::Prompt(prompt) => self.draw_prompt(buf, area, prompt),
            _ => {}
        }
        cursor
    }

    /// The column of text inside a pane: gutters on both sides, capped by `width` and centered.
    fn measure(&self, pane: Rect) -> Rect {
        let width = self.content_width(pane.width) as u16;
        let (left, right) = gutters(pane.width, self.gutter);
        let available = pane.width.saturating_sub(left + right);
        Rect {
            x: pane.x + left + available.saturating_sub(width) / 2,
            width: width.min(pane.width),
            ..pane
        }
    }

    /// Draws the rendered document in `area`, the reader's page or the editor's preview, with
    /// its scrollbar at the right edge of `scrollbar`.
    fn draw_document(&mut self, buf: &mut Buffer, area: Rect, scrollbar: Rect) {
        let text = self.measure(area);
        let content_width = text.width as usize;
        let x = text.x;
        self.ensure_layout(self.content_width(area.width));
        self.view_height = area.height as usize;
        self.clamp_scroll();
        if let Some(offset) = self.pending_source.take() {
            self.scroll = self.layout.line_for_source(offset).min(self.max_scroll());
            self.land_on_match();
        }
        if let Some(anchor) = self.pending_anchor.take() {
            match self.layout.line_for_anchor(&anchor) {
                Some(line) => self.scroll = line.min(self.max_scroll()),
                None => self.notice = Some(format!("no heading #{anchor}")),
            }
        }
        if self.focus != Focus::Outline {
            let row = self.active_heading().and_then(|h| self.outline.row_for(h));
            self.outline.list.select(row);
        }
        let active = self.active_heading();
        self.outline.set_active(active);
        self.content_origin = (x, area.y);
        self.content_cols = content_width as u16;
        if self.layout.lines.is_empty() {
            let notice = if self.project.is_some() && self.file.is_none() {
                "No Markdown files here yet."
            } else {
                "Nothing to show, the file is empty."
            };
            buf.set_stringn(x, area.y, notice, content_width, self.theme.faint());
        }
        for (row, line) in self
            .layout
            .lines
            .iter()
            .skip(self.scroll)
            .take(self.view_height)
            .enumerate()
        {
            let y = area.y + row as u16;
            buf.set_line(x, y, line, content_width as u16);
            if line.width() > content_width {
                buf[(x + content_width as u16 - 1, y)]
                    .set_symbol(self.theme.glyphs.ellipsis)
                    .set_style(self.theme.faint());
            }
        }
        self.draw_images(buf, x, area.y, content_width as u16);
        self.draw_matches(buf, x, area.y, content_width as u16);
        if let Some(link) = self.link.and_then(|i| self.layout.links.get(i))
            && link.line >= self.scroll
            && link.line < self.scroll + self.view_height
        {
            let row = area.y + (link.line - self.scroll) as u16;
            let glyphs = &self.theme.glyphs;
            for col in link.start..link.end.min(content_width as u16) {
                let cell = &mut buf[(x + col, row)];
                let drawn = [glyphs.link_open, glyphs.link_close].contains(&cell.symbol());
                if drawn && !cell.symbol().trim().is_empty() {
                    cell.set_style(self.theme.accent());
                } else {
                    cell.set_style(self.theme.status_chip());
                }
            }
        }
        if self.layout.lines.len() > self.view_height {
            let mut state = ScrollbarState::new(self.max_scroll() + 1)
                .position(self.scroll)
                .viewport_content_length(self.view_height);
            Scrollbar::new(ScrollbarOrientation::VerticalRight)
                .begin_symbol(None)
                .end_symbol(None)
                .track_symbol(Some(self.theme.glyphs.scroll_track))
                .thumb_symbol(self.theme.glyphs.scroll_thumb)
                .track_style(self.theme.rule())
                .thumb_style(self.theme.faint())
                .render(
                    Rect {
                        x: scrollbar.x,
                        width: scrollbar.width,
                        ..area
                    },
                    buf,
                    &mut state,
                );
        }
    }

    fn draw_divider(&self, buf: &mut Buffer, divider: Rect) {
        let (symbol, style) = if divider.width == 1 {
            (self.theme.glyphs.edge, self.theme.table_border())
        } else {
            (self.theme.glyphs.rule, self.theme.table_border())
        };
        for y in divider.top()..divider.bottom() {
            for x in divider.left()..divider.right() {
                buf[(x, y)].set_symbol(symbol).set_style(style);
            }
        }
    }

    fn draw_prompt(&mut self, buf: &mut Buffer, area: Rect, prompt: Prompt) {
        let (question, keys) = self.prompt_text(prompt);
        let w = (width(&question).max(width(&keys)) as u16 + 4)
            .max(24)
            .min(area.width.saturating_sub(2));
        let popup = centered(area, w, 4);
        Clear.render(popup, buf);
        let title = match prompt {
            Prompt::Leave => " Unsaved changes ",
            Prompt::Overwrite { .. } => " Changed on disk ",
            Prompt::Quit => " Unsaved changes ",
            Prompt::Open => " Outside mido ",
        };
        let block = self.popup_block(title);
        let inner = block.inner(popup);
        block.render(popup, buf);
        let room = inner.width.saturating_sub(1) as usize;
        buf.set_stringn(inner.x + 1, inner.y, &question, room, self.theme.text());
        buf.set_stringn(
            inner.x + 1,
            inner.y + 1,
            &keys,
            room,
            Style::new().fg(self.theme.accent),
        );
    }

    fn draw_edit_status(&mut self, buf: &mut Buffer, area: Rect) {
        let target = self.link_target().filter(|_| self.focus == Focus::Content);
        let Some(session) = &mut self.edit else {
            return;
        };
        let style = self.theme.status();
        buf.set_style(area, style);
        let modified = if session.dirty() { " [+]" } else { "" };
        let chip = format!(" {}{modified} ", session.name());
        let (row, col) = session.position();
        let position = format!("Ln {}, Col {} ", row + 1, col + 1);
        let find = &session.find;
        let middle = if let Some(notice) = &self.notice {
            notice.clone()
        } else if let Some(target) = target {
            target
        } else if self.focus == Focus::Content {
            format!(
                "preview: {} sync {}  {}/{} resize  {} edit  Esc done",
                self.keymap.first(Action::Sync),
                if self.sync { "on" } else { "off" },
                self.keymap.first(Action::SplitNarrower),
                self.keymap.first(Action::SplitWider),
                self.keymap.first(Action::Editor),
            )
        } else if find.typing || !find.query.is_empty() {
            let cursor = if find.typing {
                self.theme.glyphs.cursor
            } else {
                ""
            };
            let count = match (find.current, find.matches.len()) {
                (_, 0) if find.query.is_empty() => String::new(),
                (_, 0) => "  no matches".to_string(),
                (Some(i), n) => format!("  {}/{n}", i + 1),
                (None, n) => format!("  {n}"),
            };
            format!("find: {}{cursor}{count}", find.query)
        } else {
            let esc = if self.preview_area.is_some() {
                "preview"
            } else {
                "done"
            };
            format!(
                "{} save  Esc {esc}  F1 keys",
                self.keymap.first(Action::Save)
            )
        };
        let right_x = area.x + area.width.saturating_sub(width(&position) as u16);
        let chip_room = right_x.saturating_sub(area.x + 1) as usize;
        let (after_chip, _) =
            buf.set_stringn(area.x, area.y, &chip, chip_room, self.theme.status_chip());
        buf.set_string(
            right_x,
            area.y,
            &position,
            style.add_modifier(Modifier::BOLD),
        );
        let mid_x = after_chip + 2;
        let free = right_x.saturating_sub(mid_x + 1) as usize;
        buf.set_stringn(
            mid_x,
            area.y,
            &middle,
            free,
            style.patch(self.theme.muted()),
        );
    }

    fn draw_images(&mut self, buf: &mut Buffer, x: u16, y: u16, width: u16) {
        if !self.images.active() || self.layout.images.is_empty() {
            return;
        }
        let base = self.base_dir();
        let area = Rect {
            x,
            y,
            width,
            height: self.view_height as u16,
        };
        let slots = self.layout.images.clone();
        for slot in slots {
            let top = slot.line as i64 - self.scroll as i64;
            if top + slot.rows as i64 <= 0 || top >= self.view_height as i64 {
                continue;
            }
            if let Some(protocol) = self.images.protocol(&slot.url, &base, slot.cols, slot.rows) {
                let position = SignedPosition {
                    x: slot.col as i16,
                    y: top as i16,
                };
                SlicedImage::new(protocol, position).render(area, buf);
            }
        }
    }

    fn draw_footnote(&mut self, buf: &mut Buffer, area: Rect) {
        let Some(note) = self
            .footnote
            .as_ref()
            .and_then(|label| self.doc.footnotes.iter().find(|n| n.label == *label))
        else {
            return;
        };
        let doc = Document {
            front_matter: None,
            blocks: note.blocks.clone(),
            footnotes: Vec::new(),
        };
        let w = area.width.saturating_sub(6).clamp(20, 72);
        let out = layout(&doc, &self.theme, w.saturating_sub(4).max(8) as usize);
        let h = (out.lines.len() as u16 + 2).min(area.height.saturating_sub(2).max(3));
        let popup = centered(area, w, h);
        Clear.render(popup, buf);
        let block = self
            .popup_block(&format!(
                " Footnote {} ",
                footnote_label(&note.label, self.theme.glyphs.superscript)
            ))
            .title_bottom(self.hint(" any key closes "));
        Paragraph::new(out.lines)
            .block(block.padding(ratatui::widgets::Padding::horizontal(1)))
            .render(popup, buf);
    }

    fn draw_finder(&mut self, buf: &mut Buffer, area: Rect) {
        let items: Vec<(String, Vec<u32>)> = self
            .finder
            .hits
            .iter()
            .map(|h| (h.label.clone(), h.indices.clone()))
            .collect();
        let picker = Picker {
            title: " Find file ".to_string(),
            query: self.finder.query.clone(),
            items,
            selected: self.finder.selected,
            empty: "No matches",
        };
        self.draw_picker(buf, area, picker);
    }

    fn draw_grep(&mut self, buf: &mut Buffer, area: Rect) {
        let items: Vec<(String, Vec<u32>)> = self
            .grep
            .hits
            .iter()
            .map(|h| (h.label.clone(), h.indices.clone()))
            .collect();
        let title = if self.grep.query.is_empty() {
            " Search files ".to_string()
        } else {
            format!(
                " Search files {} {} ",
                self.theme.glyphs.dot,
                self.grep.summary()
            )
        };
        let picker = Picker {
            title,
            query: self.grep.query.clone(),
            items,
            selected: self.grep.selected,
            empty: if self.grep.query.is_empty() {
                "Type to search every file in the folder"
            } else {
                "No matches"
            },
        };
        self.draw_picker(buf, area, picker);
    }

    /// A popup with a query line and a list of labels, matched characters in bold.
    fn draw_picker(&mut self, buf: &mut Buffer, area: Rect, picker: Picker) {
        let w = area.width.saturating_sub(6).clamp(20, 90);
        let rows = picker.items.len().max(1) as u16;
        let h = (rows + 4).min(area.height.saturating_sub(2).max(5));
        let popup = centered(area, w, h);
        Clear.render(popup, buf);
        let block = self
            .popup_block(&picker.title)
            .title_bottom(self.hint(&format!(" Enter open {} Esc close ", self.theme.glyphs.dot)));
        let inner = block.inner(popup);
        block.render(popup, buf);
        let prompt = format!(" > {}{}", picker.query, self.theme.glyphs.cursor);
        let prompt_style = Style::new().fg(self.theme.accent);
        buf.set_stringn(
            inner.x,
            inner.y,
            &prompt,
            inner.width as usize,
            prompt_style,
        );
        let list_area = Rect {
            y: inner.y + 2,
            height: inner.height.saturating_sub(2),
            ..inner
        };
        if picker.items.is_empty() {
            let room = list_area.width.saturating_sub(3) as usize;
            buf.set_stringn(
                list_area.x + 3,
                list_area.y,
                picker.empty,
                room,
                self.theme.faint(),
            );
            return;
        }
        let items: Vec<ListItem> = picker
            .items
            .iter()
            .map(|(label, indices)| {
                let mut spans = Vec::new();
                let mut run = String::new();
                let mut run_hit = false;
                for (i, c) in label.chars().enumerate() {
                    let is_hit = indices.binary_search(&(i as u32)).is_ok();
                    if is_hit != run_hit && !run.is_empty() {
                        spans.push(self.finder_span(std::mem::take(&mut run), run_hit));
                    }
                    run_hit = is_hit;
                    run.push(c);
                }
                if !run.is_empty() {
                    spans.push(self.finder_span(run, run_hit));
                }
                ListItem::new(Line::from(spans))
            })
            .collect();
        let mut state = ListState::default().with_selected(Some(picker.selected));
        let list = List::new(items)
            .highlight_style(self.theme.selected())
            .highlight_symbol(self.theme.glyphs.collapsed);
        StatefulWidget::render(list, list_area, buf, &mut state);
    }

    fn finder_span(&self, text: String, matched: bool) -> Span<'static> {
        if matched {
            Span::styled(
                text,
                Style::new()
                    .fg(self.theme.accent)
                    .add_modifier(Modifier::BOLD),
            )
        } else {
            Span::styled(text, self.theme.text())
        }
    }

    fn content_width(&self, area_width: u16) -> usize {
        let (left, right) = gutters(area_width, self.gutter);
        let available = area_width.saturating_sub(left + right) as usize;
        self.max_width
            .map_or(available, |cap| available.min(cap))
            .max(4)
    }

    fn plan_panels(&self, body: Rect) -> (Option<Rect>, Option<Rect>, Rect) {
        let margin: u16 = match body.height {
            0..=5 => 0,
            6..=9 => 1,
            _ => 2,
        };
        let mut left = body.x;
        let mut right = body.right();
        let mut files = None;
        let mut outline = None;
        let editing = self.edit.is_some();
        let split_room = self.split_min_width();
        if body.height >= 7 && !self.focus_mode {
            let (wanted, forced) = match self.show_files {
                Some(v) => (v, true),
                None => (self.project.is_some(), false),
            };
            let min = if forced {
                MIN_CONTENT_FORCED
            } else {
                MIN_CONTENT_AUTO
            }
            .max(split_room);
            let w = (body.width / 4).clamp(22, 32);
            if wanted && (right - left).saturating_sub(w) >= min {
                files = Some(Rect {
                    x: left,
                    y: body.y,
                    width: w,
                    height: body.height,
                });
                left += w;
            }
            let (wanted, forced) = match self.show_outline {
                _ if editing => (false, false),
                Some(v) => (v, true),
                None => (true, false),
            };
            let min = if forced {
                MIN_CONTENT_FORCED
            } else {
                MIN_CONTENT_AUTO
            };
            let widest = self.outline_widest.max(11) as u16;
            let w = (widest + 7).clamp(18, 32).min(body.width / 3).max(14);
            if wanted && (right - left).saturating_sub(w + 2) >= min {
                let list_width = w.saturating_sub(4);
                let rows = self
                    .outline
                    .rows
                    .iter()
                    .map(|r| {
                        let label = &self.layout.headings[r.index].text;
                        wrap_label(label, label_width(list_width, &r.prefix, r.marker)).len()
                    })
                    .sum::<usize>()
                    .max(1) as u16;
                let h = (rows + 4)
                    .clamp(5, body.height.saturating_sub(2 * margin.max(1)).max(5))
                    .min(body.height);
                outline = Some(Rect {
                    x: right - 2 - w,
                    y: body.y + margin.max(1).min(body.height.saturating_sub(h)),
                    width: w,
                    height: h,
                });
                right -= w + 2;
            }
        }
        let content = Rect {
            x: left,
            y: body.y + margin,
            width: right - left,
            height: body.height - 2 * margin,
        };
        (files, outline, content)
    }

    fn card(&self, buf: &mut Buffer, panel: Rect, title: &str, focused: bool) -> Rect {
        let glass = self
            .theme
            .faint()
            .bg(self.theme.surface)
            .remove_modifier(Modifier::all());
        for y in panel.y..panel.bottom() {
            for x in panel.x..panel.right() {
                let cell = &mut buf[(x, y)];
                if self.theme.mode == ColorMode::Mono {
                    cell.reset();
                } else {
                    cell.set_style(glass);
                }
            }
        }
        let (border, title_style) = if focused {
            (
                self.theme.overlay_border(),
                Style::new()
                    .fg(self.theme.accent)
                    .add_modifier(Modifier::BOLD),
            )
        } else {
            (
                self.theme.table_border(),
                self.theme.muted().add_modifier(Modifier::BOLD),
            )
        };
        let block = Block::bordered()
            .border_set(self.theme.glyphs.border)
            .border_style(border)
            .title(Span::styled(format!(" {title} "), title_style));
        let inner = block.inner(panel);
        block.render(panel, buf);
        Rect {
            x: inner.x + 1,
            y: inner.y + 1,
            width: inner.width.saturating_sub(2),
            height: inner.height.saturating_sub(2),
        }
    }

    fn sidebar_frame(&self, buf: &mut Buffer, panel: Rect, title: &str, focused: bool) -> Rect {
        let glass = self
            .theme
            .faint()
            .bg(self.theme.surface)
            .remove_modifier(Modifier::all());
        for y in panel.y..panel.bottom() {
            for x in panel.x..panel.right() {
                let cell = &mut buf[(x, y)];
                if self.theme.mode == ColorMode::Mono {
                    cell.reset();
                } else {
                    cell.set_style(glass);
                }
            }
        }
        let (rule, title_style) = if focused {
            (
                self.theme.overlay_border(),
                Style::new()
                    .fg(self.theme.accent)
                    .add_modifier(Modifier::BOLD),
            )
        } else {
            (
                self.theme.table_border(),
                self.theme.muted().add_modifier(Modifier::BOLD),
            )
        };
        let edge = panel.right() - 1;
        for y in panel.y..panel.bottom() {
            buf[(edge, y)]
                .set_symbol(self.theme.glyphs.edge)
                .set_style(rule);
        }
        let room = panel.width.saturating_sub(3) as usize;
        buf.set_stringn(panel.x + 1, panel.y, title, room, title_style);
        Rect {
            x: panel.x + 1,
            y: panel.y + 2,
            width: panel.width.saturating_sub(3),
            height: panel.height.saturating_sub(2),
        }
    }

    fn panel_item(
        &self,
        list_width: u16,
        row: &Row,
        marker: &str,
        marker_style: Style,
        label: &str,
        label_style: Style,
    ) -> (ListItem<'static>, usize) {
        let lines = wrap_label(label, label_width(list_width, &row.prefix, marker));
        let continuation = self.continuation_prefix(&row.prefix);
        let below = match row.route {
            Route::Stop => Route::Off,
            route => route,
        };
        let (drop, drop_style) = if row.has_children && !row.collapsed {
            let style = if row.leads {
                self.theme.accent()
            } else {
                self.theme.faint()
            };
            (self.theme.glyphs.pipe, style)
        } else {
            ("  ", Style::new())
        };
        let text: Vec<Line<'static>> = lines
            .iter()
            .enumerate()
            .map(|(i, line)| {
                let mut spans = if i == 0 {
                    let mut spans = self.guides(&row.prefix, row.route);
                    spans.push(Span::styled(marker.to_string(), marker_style));
                    spans
                } else {
                    let mut spans = self.guides(&continuation, below);
                    spans.push(Span::styled(drop, drop_style));
                    spans
                };
                spans.push(Span::styled(line.clone(), label_style));
                Line::from(spans)
            })
            .collect();
        let height = text.len().max(1);
        (ListItem::new(Text::from(text)), height)
    }

    /// The connectors before a row, with the part the route runs along in the accent color.
    fn guides(&self, prefix: &str, route: Route) -> Vec<Span<'static>> {
        let quiet = self.theme.faint();
        let lit = self.theme.accent();
        let chars: Vec<char> = prefix.chars().collect();
        let cells = chars.chunks(2).count();
        chars
            .chunks(2)
            .enumerate()
            .flat_map(|(i, cell)| {
                let last = i + 1 == cells;
                let (head, tail) = match route {
                    Route::Stop if last => (lit, lit),
                    Route::Through(depth) if depth == i + 1 => {
                        (lit, if last { quiet } else { lit })
                    }
                    _ => (quiet, quiet),
                };
                let (first, rest) = cell.split_at(1);
                [
                    Span::styled(first.iter().collect::<String>(), head),
                    Span::styled(rest.iter().collect::<String>(), tail),
                ]
            })
            .collect()
    }

    fn draw_panel_list(
        buf: &mut Buffer,
        panel: &mut Panel,
        items: Vec<ListItem<'static>>,
        highlight: Style,
        focused: bool,
    ) {
        let list = List::new(items)
            .highlight_style(highlight)
            .highlight_symbol(if focused { panel.glyphs.focus_bar } else { " " });
        StatefulWidget::render(list, panel.list_area, buf, &mut panel.list);
    }

    fn draw_outline(&mut self, buf: &mut Buffer, panel: Rect) {
        let focused = self.focus == Focus::Outline;
        let list_area = self.card(buf, panel, "Outline", focused);
        self.outline.list_area = list_area;
        if list_area.width == 0 || list_area.height == 0 {
            return;
        }
        if self.outline.rows.is_empty() {
            let room = list_area.width.saturating_sub(1) as usize;
            buf.set_stringn(
                list_area.x + 1,
                list_area.y,
                "No headings",
                room,
                self.theme.faint(),
            );
            return;
        }
        let active = self.outline.active;
        let (items, heights): (Vec<ListItem>, Vec<usize>) = self
            .outline
            .rows
            .iter()
            .map(|row| {
                let heading = &self.layout.headings[row.index];
                let glyphs = &self.theme.glyphs;
                let passed = active.is_some_and(|a| row.index <= a);
                let marker = match (row.collapsed, passed) {
                    (true, _) => row.marker,
                    (false, true) => glyphs.station,
                    (false, false) => glyphs.station_ahead,
                };
                let marker_style = match (row.route, passed) {
                    (Route::Stop, _) => self.theme.accent(),
                    (_, true) => self.theme.muted(),
                    (_, false) => self.theme.faint(),
                };
                self.panel_item(
                    list_area.width,
                    row,
                    marker,
                    marker_style,
                    &heading.text,
                    self.theme.heading_text(heading.level),
                )
            })
            .unzip();
        self.outline.heights = heights;
        let highlight = if focused {
            self.theme.selected().fg(self.theme.accent)
        } else {
            self.theme.selected()
        };
        Self::draw_panel_list(buf, &mut self.outline, items, highlight, focused);
    }

    fn draw_files(&mut self, buf: &mut Buffer, panel: Rect) {
        let focused = self.focus == Focus::Files;
        let name = self
            .project
            .as_ref()
            .and_then(|p| p.entries.first())
            .map(|root| root.name.clone())
            .unwrap_or_else(|| "Files".to_string());
        let list_area = self.sidebar_frame(buf, panel, &name, focused);
        self.files.list_area = list_area;
        if list_area.width == 0 || list_area.height == 0 {
            return;
        }
        let Some(project) = &self.project else { return };
        if self.files.rows.is_empty() {
            let room = list_area.width.saturating_sub(1) as usize;
            buf.set_stringn(
                list_area.x + 1,
                list_area.y,
                "No Markdown files",
                room,
                self.theme.faint(),
            );
            return;
        }
        let current = self.current_entry();
        let (items, heights): (Vec<ListItem>, Vec<usize>) = self
            .files
            .rows
            .iter()
            .map(|row| {
                let entry = &project.entries[row.index];
                let name = if self.files_titles && !entry.is_dir {
                    entry.title.clone().unwrap_or_else(|| entry.name.clone())
                } else {
                    entry.name.clone()
                };
                let glyphs = &self.theme.glyphs;
                let icon = match (entry.is_dir, row.collapsed) {
                    (false, _) => glyphs.file,
                    (true, false) => glyphs.folder_open,
                    (true, true) => glyphs.folder_closed,
                };
                let label = format!("{icon}{name}");
                let is_current = current == Some(row.index);
                let opened = self.opened.contains(&entry.path);
                let style = if is_current {
                    Style::new()
                        .fg(self.theme.accent)
                        .add_modifier(Modifier::BOLD)
                } else if entry.is_dir {
                    self.theme.muted().add_modifier(Modifier::BOLD)
                } else if opened {
                    self.theme.muted()
                } else {
                    self.theme.text()
                };
                let marker = match (entry.is_dir, opened) {
                    (true, _) => row.marker,
                    (false, true) => glyphs.station,
                    (false, false) => glyphs.station_ahead,
                };
                let marker_style = if row.route == Route::Stop {
                    self.theme.accent()
                } else if entry.is_dir || opened {
                    self.theme.muted()
                } else {
                    self.theme.faint()
                };
                self.panel_item(list_area.width, row, marker, marker_style, &label, style)
            })
            .unzip();
        self.files.heights = heights;
        let highlight = if focused {
            self.theme.selected().fg(self.theme.accent)
        } else {
            self.theme.selected()
        };
        Self::draw_panel_list(buf, &mut self.files, items, highlight, focused);
    }

    fn draw_matches(&self, buf: &mut Buffer, x: u16, y: u16, width: u16) {
        for (i, m) in self.matches.iter().enumerate() {
            if m.line < self.scroll || m.line >= self.scroll + self.view_height {
                continue;
            }
            let row = y + (m.line - self.scroll) as u16;
            let style = self.theme.search(self.current == Some(i));
            for col in m.start..m.end.min(width) {
                buf[(x + col, row)].set_style(style);
            }
        }
    }

    /// Where the selected link goes, for the status bar.
    fn link_target(&self) -> Option<String> {
        let link = self.layout.links.get(self.link?)?;
        Some(match link.kind {
            LinkKind::Url => format!("{} {}", self.theme.glyphs.collapsed.trim_end(), link.url),
            LinkKind::Wiki => format!(
                "{} [[{}]]",
                self.theme.glyphs.collapsed.trim_end(),
                link.url
            ),
            LinkKind::Footnote => format!("footnote [^{}]", link.url),
        })
    }

    fn draw_status(&self, buf: &mut Buffer, area: Rect) {
        let style = self.theme.status();
        buf.set_style(area, style);
        let (chip, chip_style) = match self.mode {
            Mode::Search => (
                format!(" /{}{} ", self.query, self.theme.glyphs.cursor),
                self.theme.search(false),
            ),
            _ => (format!(" {} ", self.title()), self.theme.status_chip()),
        };
        let position = if self.layout.lines.len() <= self.view_height {
            "All".to_string()
        } else if self.scroll == 0 {
            "Top".to_string()
        } else if self.scroll >= self.max_scroll() {
            "Bot".to_string()
        } else {
            format!("{}%", self.scroll * 100 / self.max_scroll())
        };
        let middle = if let Some(notice) = &self.notice {
            notice.clone()
        } else if let Some(target) = self.link_target() {
            target
        } else if !self.query.is_empty() && self.mode != Mode::Search {
            let n = self.current.map(|i| i + 1).unwrap_or(0);
            format!("/{}  {}/{}", self.query, n, self.matches.len())
        } else {
            let (down, up) = (
                self.keymap.first(Action::ScrollDown),
                self.keymap.first(Action::ScrollUp),
            );
            match self.focus {
                Focus::Outline => format!("outline: {down}/{up} follow  space fold  Tab back"),
                Focus::Files => {
                    format!("files: {down}/{up} move  Enter open  space fold  T titles")
                }
                Focus::Content | Focus::Editor => String::new(),
            }
        };
        let hints = if area.width >= 48 {
            format!(
                "{} help  {} quit  ",
                self.keymap.first(Action::Help),
                self.keymap.first(Action::Quit)
            )
        } else {
            String::new()
        };
        let hints = hints.as_str();
        let right_width = (width(hints) + width(&position) + 1) as u16;
        let right_x = area.x + area.width.saturating_sub(right_width);
        let chip_room = right_x.saturating_sub(area.x + 1) as usize;
        let (after_chip, _) = buf.set_stringn(area.x, area.y, &chip, chip_room, chip_style);
        buf.set_string(right_x, area.y, hints, style.patch(self.theme.muted()));
        let position_x = right_x + width(hints) as u16;
        buf.set_string(
            position_x,
            area.y,
            &position,
            style.add_modifier(Modifier::BOLD),
        );
        if !middle.is_empty() {
            let mid_x = after_chip + 2;
            let free = right_x.saturating_sub(mid_x + 1) as usize;
            buf.set_stringn(
                mid_x,
                area.y,
                &middle,
                free,
                style.patch(self.theme.muted()),
            );
        }
    }

    fn draw_help(&mut self, buf: &mut Buffer, area: Rect) {
        let sections = self.keymap.sections();
        let key_width = sections
            .iter()
            .flat_map(|(_, rows)| rows)
            .map(|(k, _)| width(&keys::plain(k)))
            .max()
            .unwrap_or(0);
        let mut lines: Vec<Line> = Vec::with_capacity(self.help_rows());
        for (i, (title, rows)) in sections.iter().enumerate() {
            if i > 0 {
                lines.push(Line::default());
            }
            lines.push(Line::from(Span::styled(
                format!(" {title}"),
                self.theme.text().add_modifier(Modifier::BOLD),
            )));
            for (k, action) in rows {
                let k = keys::plain(k);
                lines.push(Line::from(vec![
                    Span::styled(
                        format!(" {k:<key_width$}  "),
                        Style::new().fg(self.theme.accent),
                    ),
                    Span::styled((*action).to_string(), self.theme.text()),
                ]));
            }
        }
        let w = (lines.iter().map(Line::width).max().unwrap_or(0) as u16 + 3).min(area.width);
        let h = (lines.len() as u16 + 2).min(area.height);
        let popup = centered(area, w, h);
        let visible = popup.height.saturating_sub(2) as usize;
        let max_scroll = lines.len().saturating_sub(visible);
        self.help_scroll = self.help_scroll.min(max_scroll);
        let hint = if max_scroll > 0 {
            format!(
                " {}/{} scroll {} any other key closes ",
                self.keymap.first(Action::ScrollDown),
                self.keymap.first(Action::ScrollUp),
                self.theme.glyphs.dot
            )
        } else {
            " any key closes ".to_string()
        };
        Clear.render(popup, buf);
        let block = self.popup_block(" Keys ").title_bottom(self.hint(&hint));
        Paragraph::new(lines)
            .block(block)
            .scroll((self.help_scroll as u16, 0))
            .render(popup, buf);
    }

    fn draw_toc(&mut self, buf: &mut Buffer, area: Rect) {
        let items: Vec<ListItem> = self
            .layout
            .headings
            .iter()
            .map(|h| {
                let indent = "  ".repeat(h.level.saturating_sub(1) as usize);
                ListItem::new(Line::from(vec![
                    Span::raw(indent),
                    Span::styled(h.text.clone(), self.theme.heading_text(h.level)),
                ]))
            })
            .collect();
        let widest = self
            .layout
            .headings
            .iter()
            .map(|h| width(&h.text) + 2 * h.level as usize + 6)
            .max()
            .unwrap_or(20) as u16;
        let w = widest.max(32).min(area.width.saturating_sub(4).max(10));
        let h = (items.len() as u16 + 2).min(area.height.saturating_sub(2).max(3));
        let popup = centered(area, w, h);
        Clear.render(popup, buf);
        let block = self
            .popup_block(" Contents ")
            .title_bottom(self.hint(&format!(" Enter jump {} Esc close ", self.theme.glyphs.dot)));
        let list = List::new(items)
            .block(block)
            .highlight_style(self.theme.selected())
            .highlight_symbol(self.theme.glyphs.collapsed);
        StatefulWidget::render(list, popup, buf, &mut self.toc);
    }

    fn popup_block(&self, title: &str) -> Block<'static> {
        Block::bordered()
            .border_set(self.theme.glyphs.border)
            .border_style(self.theme.overlay_border())
            .title(Span::styled(
                title.to_string(),
                self.theme.text().add_modifier(Modifier::BOLD),
            ))
    }

    fn hint(&self, text: &str) -> Line<'static> {
        Line::from(Span::styled(text.to_string(), self.theme.faint())).right_aligned()
    }

    fn continuation_prefix(&self, prefix: &str) -> String {
        let glyphs = &self.theme.glyphs;
        if let Some(head) = prefix.strip_suffix(glyphs.branch) {
            format!("{head}{}", glyphs.pipe)
        } else if let Some(head) = prefix.strip_suffix(glyphs.last) {
            format!("{head}  ")
        } else {
            prefix.to_string()
        }
    }
}

fn label_width(list_width: u16, prefix: &str, marker: &str) -> usize {
    (list_width as usize)
        .saturating_sub(1 + width(prefix) + width(marker))
        .max(4)
}

fn wrap_label(label: &str, width: usize) -> Vec<String> {
    let lines: Vec<String> = wrap(&[Piece::text(label, Style::new())], width)
        .into_iter()
        .map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect())
        .collect();
    if lines.is_empty() {
        vec![String::new()]
    } else {
        lines
    }
}

/// Left and right gutters. The right one holds the scrollbar, so it never drops below one.
fn gutters(width: u16, gutter: u16) -> (u16, u16) {
    match width {
        0..=29 => (0, 1),
        30..=59 => (gutter.min(1), 1),
        _ => (gutter, gutter.max(1)),
    }
}

fn centered(area: Rect, w: u16, h: u16) -> Rect {
    let w = w.min(area.width);
    let h = h.min(area.height);
    Rect {
        x: area.x + (area.width - w) / 2,
        y: area.y + (area.height - h) / 2,
        width: w,
        height: h,
    }
}

struct Picker {
    title: String,
    query: String,
    items: Vec<(String, Vec<u32>)>,
    selected: usize,
    empty: &'static str,
}
