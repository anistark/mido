mod draw;
mod editing;
mod finder;
mod grep;
mod images;
pub mod keys;
mod positions;
mod preview;
mod search;
mod watch;

use std::collections::HashSet;
use std::ffi::OsString;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::Result;
use crossterm::event::{
    DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture, Event,
    KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use crossterm::execute;
use ratatui::DefaultTerminal;
use ratatui::layout::{Position, Rect};
use ratatui::widgets::ListState;
use ratatui_image::picker::Picker;

use crate::config::{DEFAULT_SPLIT_RATIO, Split};
use crate::edit::clipboard;
use crate::markdown::{Document, parse};
use crate::project::{Project, default_extensions, display_path, is_markdown};
use crate::render::badge::badge_urls;
use crate::render::glyphs::Glyphs;
use crate::render::layout::{FrontMatterView, Layout, Options, image_urls, layout_with};
use crate::render::theme::Theme;
use crate::render::tree as outline;
use crate::render::wrap::{LinkKind, url_scheme, width};
use crate::text::{self, Text};
use editing::{Prompt, Session};
use images::Images;
use keys::{Action, Keymap};
pub use positions::Positions;
pub use preview::Preview;
use search::Match;
use watch::FileWatcher;

const TAB_CHORD: Duration = Duration::from_secs(1);
/// Link schemes opened without asking. Anything else, and any local file that is not
/// Markdown, goes to the system only after a yes, since the system may run it.
const SAFE_SCHEMES: &[&str] = &["http", "https", "mailto"];
const TICK: Duration = Duration::from_millis(100);

/// Everything the config decides for the viewer.
#[derive(Debug, Clone)]
pub struct Settings {
    pub theme: Theme,
    pub max_width: Option<usize>,
    pub gutter: u16,
    pub keymap: Keymap,
    pub front_matter: FrontMatterView,
    pub extensions: Vec<String>,
    pub split: Split,
    pub split_ratio: u16,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: Theme::dark(),
            max_width: None,
            gutter: 2,
            keymap: Keymap::default(),
            front_matter: FrontMatterView::Collapsed,
            extensions: default_extensions(),
            split: Split::default(),
            split_ratio: DEFAULT_SPLIT_RATIO,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Nav {
    Down,
    Up,
    Top,
    Bottom,
}

pub enum Source {
    Stdin,
    File(PathBuf),
    Project {
        project: Project,
        file: Option<PathBuf>,
    },
}

impl Source {
    pub fn read(&self) -> io::Result<Text> {
        match self {
            Source::File(path) => text::read(path),
            Source::Project { project, file } => match file {
                Some(file) => text::read(&project.absolute(file)),
                None => Ok(Text::default()),
            },
            Source::Stdin => {
                let mut bytes = Vec::new();
                io::stdin().read_to_end(&mut bytes)?;
                text::decode(&bytes)
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    View,
    Help,
    Toc,
    Search,
    Finder,
    Grep,
    Footnote,
    Prompt(Prompt),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Focus {
    Files,
    Content,
    Outline,
    Editor,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Visit {
    file: Option<PathBuf>,
    scroll: usize,
}

struct Panel {
    list: ListState,
    tree: outline::Tree,
    collapsed: HashSet<usize>,
    rows: Vec<outline::Row>,
    area: Option<Rect>,
    list_area: Rect,
    heights: Vec<usize>,
    hide_root: bool,
    glyphs: Glyphs,
    /// The node the route leads to: the open file or the section being read.
    active: Option<usize>,
}

impl Panel {
    fn new(hide_root: bool, glyphs: Glyphs) -> Self {
        Self {
            list: ListState::default(),
            tree: outline::Tree::default(),
            collapsed: HashSet::new(),
            rows: Vec::new(),
            area: None,
            list_area: Rect::default(),
            heights: Vec::new(),
            hide_root,
            glyphs,
            active: None,
        }
    }

    fn set_active(&mut self, active: Option<usize>) {
        if self.active != active {
            self.active = active;
            self.refresh();
        }
    }

    fn rebuild(&mut self, tree: outline::Tree) {
        self.tree = tree;
        self.collapsed.retain(|&i| self.tree.has_children(i));
        self.refresh();
    }

    fn refresh(&mut self) {
        self.rows = self.tree.rows(&self.collapsed, &self.glyphs, self.active);
        if self.hide_root {
            self.rows.retain(|r| r.index != 0);
        }
    }

    fn selected(&self) -> Option<usize> {
        self.list.selected().filter(|&r| r < self.rows.len())
    }

    fn row_for(&self, node: usize) -> Option<usize> {
        let shown = self.tree.visible_ancestor(node, &self.collapsed);
        self.rows.iter().position(|r| r.index == shown)
    }

    fn toggle(&mut self, row: usize) -> bool {
        let Some(r) = self.rows.get(row) else {
            return false;
        };
        if !r.has_children {
            return false;
        }
        let node = r.index;
        if !self.collapsed.remove(&node) {
            self.collapsed.insert(node);
        }
        self.refresh();
        self.list.select(self.row_for(node));
        true
    }

    fn fold_all(&mut self, fold: bool) {
        let keep = self.selected().map(|r| self.rows[r].index);
        let first = usize::from(self.hide_root);
        self.collapsed = if fold {
            (first..self.tree.len())
                .filter(|&i| self.tree.has_children(i))
                .collect()
        } else {
            HashSet::new()
        };
        self.refresh();
        if let Some(node) = keep {
            self.list.select(self.row_for(node));
        }
    }

    fn row_at(&self, mouse: &MouseEvent) -> Option<(usize, bool)> {
        let list = self.list_area;
        if mouse.row < list.y || mouse.row >= list.bottom() {
            return None;
        }
        let mut y = list.y;
        for row in self.list.offset()..self.rows.len() {
            let height = self.heights.get(row).copied().unwrap_or(1).max(1) as u16;
            if mouse.row < y + height {
                let r = &self.rows[row];
                let toggle_col = list.x + 1 + width(&r.prefix) as u16;
                let on_marker = r.has_children
                    && mouse.row == y
                    && (toggle_col..toggle_col + 2).contains(&mouse.column);
                return Some((row, on_marker));
            }
            y += height;
        }
        None
    }
}

pub struct App {
    project: Option<Project>,
    file: Option<PathBuf>,
    doc: Document,
    theme: Theme,
    max_width: Option<usize>,
    gutter: u16,
    keymap: Keymap,
    extensions: Vec<String>,
    layout: Layout,
    layout_width: usize,
    scroll: usize,
    view_height: usize,
    mode: Mode,
    focus: Focus,
    tab_chord: Option<(Focus, Instant)>,
    show_files: Option<bool>,
    show_outline: Option<bool>,
    focus_mode: bool,
    files: Panel,
    files_titles: bool,
    outline: Panel,
    outline_widest: usize,
    link: Option<usize>,
    /// Folders folded shut in the document's directory trees, by source offset.
    folded: HashSet<usize>,
    back: Vec<Visit>,
    forward: Vec<Visit>,
    pending_anchor: Option<String>,
    content_origin: (u16, u16),
    content_cols: u16,
    query: String,
    search_origin: usize,
    matches: Vec<Match>,
    current: Option<usize>,
    toc: ListState,
    help_scroll: usize,
    finder: finder::Finder,
    grep: grep::Grep,
    grep_jump: bool,
    watcher: Option<FileWatcher>,
    images: Images,
    front_matter: FrontMatterView,
    front_matter_default: FrontMatterView,
    footnote: Option<String>,
    opening: Option<OsString>,
    edit_request: bool,
    edit: Option<Session>,
    clipboard: Option<String>,
    yanked: Option<(usize, usize)>,
    positions: Option<Positions>,
    /// Files in the folder that have been opened, by their path under its root.
    opened: HashSet<PathBuf>,
    pending_source: Option<usize>,
    line_starts: Vec<usize>,
    split: bool,
    split_mode: Split,
    split_ratio: u16,
    sync: bool,
    driver: Focus,
    synced: Option<usize>,
    preview_version: Option<u64>,
    seen_version: Option<u64>,
    edited_at: Instant,
    preview_area: Option<Rect>,
    worker: Option<preview::Worker>,
    notice: Option<String>,
    quit: bool,
}

impl App {
    pub fn new(source: Source, text: &str, max_width: Option<usize>) -> Self {
        Self::with_settings(
            source,
            text,
            Settings {
                max_width,
                ..Settings::default()
            },
        )
    }

    pub fn with_settings(source: Source, text: &str, settings: Settings) -> Self {
        let (project, file) = match source {
            Source::Stdin => (None, None),
            Source::File(path) => (None, Some(path)),
            Source::Project { project, file } => {
                let file = file.map(|f| project.absolute(&f));
                (Some(project), file)
            }
        };
        let watcher = match (&project, &file) {
            (Some(project), _) => FileWatcher::tree(&project.root).ok(),
            (None, Some(path)) => FileWatcher::file(path).ok(),
            (None, None) => None,
        };
        let mut app = Self {
            project,
            file,
            doc: parse(text),
            files: Panel::new(true, settings.theme.glyphs),
            outline: Panel::new(false, settings.theme.glyphs),
            theme: settings.theme,
            max_width: settings.max_width,
            gutter: settings.gutter,
            keymap: settings.keymap,
            extensions: settings.extensions,
            layout: Layout::default(),
            layout_width: 0,
            scroll: 0,
            view_height: 1,
            mode: Mode::View,
            focus: Focus::Content,
            tab_chord: None,
            show_files: None,
            show_outline: None,
            focus_mode: false,
            files_titles: false,
            outline_widest: 0,
            link: None,
            folded: HashSet::new(),
            back: Vec::new(),
            forward: Vec::new(),
            pending_anchor: None,
            content_origin: (0, 0),
            content_cols: 0,
            query: String::new(),
            search_origin: 0,
            matches: Vec::new(),
            current: None,
            toc: ListState::default(),
            help_scroll: 0,
            finder: finder::Finder::new(),
            grep: grep::Grep::default(),
            grep_jump: false,
            watcher,
            images: Images::new(),
            front_matter: settings.front_matter,
            front_matter_default: settings.front_matter,
            footnote: None,
            opening: None,
            edit_request: false,
            edit: None,
            clipboard: None,
            yanked: None,
            positions: None,
            opened: HashSet::new(),
            pending_source: None,
            line_starts: preview::line_starts(text),
            split: false,
            split_mode: settings.split,
            split_ratio: settings.split_ratio,
            sync: true,
            driver: Focus::Editor,
            synced: None,
            preview_version: None,
            seen_version: None,
            edited_at: Instant::now(),
            preview_area: None,
            worker: None,
            notice: None,
            quit: false,
        };
        app.rebuild_files();
        app
    }

    pub fn set_picker(&mut self, picker: Picker) {
        self.images.set_picker(picker);
        self.layout_width = 0;
    }

    pub fn set_remote_images(&mut self, remote: bool) {
        self.images.remote = remote;
    }

    pub fn set_sidebar(&mut self, outline: Option<bool>) {
        self.show_outline = outline;
    }

    pub fn set_files(&mut self, files: Option<bool>) {
        self.show_files = files;
    }

    pub fn press(&mut self, code: KeyCode) {
        self.key(KeyEvent::from(code));
    }

    pub fn paste_text(&mut self, text: &str) {
        self.paste(text);
    }

    /// Keeps where each file was left in `positions`, and opens the current file there.
    pub fn remember_positions(&mut self, positions: Positions) {
        if let Some(root) = self
            .project
            .as_ref()
            .and_then(|p| p.root.canonicalize().ok())
        {
            self.opened.extend(
                positions
                    .files()
                    .filter_map(|file| file.strip_prefix(&root).ok())
                    .map(Path::to_path_buf),
            );
        }
        self.positions = Some(positions);
        if let Some(file) = self.file.clone() {
            self.resume(&file);
        }
    }

    /// Records the position in the current file and writes the list out.
    pub fn save_positions(&mut self) -> io::Result<()> {
        self.remember_here();
        self.positions.as_mut().map_or(Ok(()), Positions::save)
    }

    fn remember_here(&mut self) {
        if self.pending_source.is_some() || self.layout.lines.is_empty() {
            return;
        }
        let offset = if self.scroll == 0 {
            Some(0)
        } else {
            self.layout.source_at(self.scroll)
        };
        if let (Some(positions), Some(file), Some(offset)) =
            (&mut self.positions, &self.file, offset)
        {
            positions.set(file, offset);
        }
    }

    fn resume(&mut self, file: &Path) {
        let Some(offset) = self.positions.as_ref().and_then(|p| p.get(file)) else {
            return;
        };
        self.pending_source = Some(offset);
        self.notice.get_or_insert_with(|| {
            format!(
                "back where you left off, {} goes to the top",
                self.keymap.first(Action::Top)
            )
        });
    }

    pub fn set_notice(&mut self, notice: String) {
        self.notice = Some(notice);
    }

    pub fn notice(&self) -> Option<&str> {
        self.notice.as_deref()
    }

    pub fn mouse_event(&mut self, mouse: MouseEvent) {
        self.mouse(mouse);
    }

    pub fn current_file(&self) -> Option<&Path> {
        self.file.as_deref()
    }

    pub fn run(mut self) -> Result<()> {
        let mut terminal = ratatui::try_init()?;
        let picker = Picker::from_query_stdio().unwrap_or_else(|_| Picker::halfblocks());
        self.set_picker(picker);
        execute!(io::stdout(), EnableMouseCapture, EnableBracketedPaste)?;
        let hook = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            let _ = execute!(io::stdout(), DisableMouseCapture, DisableBracketedPaste);
            hook(info);
        }));
        let result = self.guarded(|app| app.event_loop(&mut terminal));
        let _ = execute!(io::stdout(), DisableMouseCapture, DisableBracketedPaste);
        ratatui::restore();
        let _ = self.save_positions();
        result
    }

    fn event_loop(&mut self, terminal: &mut DefaultTerminal) -> Result<()> {
        loop {
            self.receive_layout();
            let due = self.refresh_preview(false);
            terminal.draw(|frame| self.draw(frame))?;
            if let Some(text) = self.clipboard.take() {
                execute!(
                    io::stdout(),
                    crossterm::style::Print(clipboard::osc52(&text))
                )?;
                clipboard::copy_local(&text);
            }
            let wait = if self.awaiting_layout() {
                Duration::from_millis(4)
            } else {
                due.map_or(TICK, |d| d.min(TICK))
            };
            if crossterm::event::poll(wait)? {
                match crossterm::event::read()? {
                    Event::Key(key) if key.kind != KeyEventKind::Release => self.key(key),
                    Event::Mouse(mouse) => self.mouse(mouse),
                    Event::Paste(text) => self.paste(&text),
                    _ => {}
                }
            }
            if self
                .tab_chord
                .is_some_and(|(_, at)| at.elapsed() > TAB_CHORD)
            {
                self.tab_chord = None;
            }
            let changed = self
                .watcher
                .as_ref()
                .map(FileWatcher::drain)
                .unwrap_or_default();
            if !changed.is_empty() {
                self.on_fs_change(&changed);
            }
            if self.edit_request {
                self.edit_request = false;
                self.run_editor(terminal)?;
            }
            if self.quit {
                return Ok(());
            }
        }
    }

    fn on_fs_change(&mut self, paths: &[PathBuf]) {
        let current = self.file.as_deref();
        let in_project = self.project.is_some();
        let same_file = |p: &Path| match current {
            Some(cur) if in_project => p == cur,
            Some(cur) => p.file_name() == cur.file_name(),
            None => false,
        };
        let touches_current = paths.iter().any(|p| same_file(p));
        let tree_changed = in_project
            && paths
                .iter()
                .any(|p| !same_file(p) && is_markdown(p, &self.extensions));
        if touches_current && self.editing() {
            self.disk_changed_while_editing();
        } else if touches_current {
            self.reload();
        }
        if tree_changed {
            self.rescan_project();
        }
    }

    fn rescan_project(&mut self) {
        let Some(project) = &self.project else { return };
        let folded: HashSet<PathBuf> = self
            .files
            .collapsed
            .iter()
            .filter_map(|&i| project.entries.get(i).map(|e| e.path.clone()))
            .collect();
        let selected = self
            .files
            .selected()
            .and_then(|r| self.files.rows.get(r))
            .and_then(|r| project.entries.get(r.index).map(|e| e.path.clone()));
        let fresh = Project::scan_with(&project.root, &project.extensions);
        self.files.collapsed = fresh
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| folded.contains(&e.path))
            .map(|(i, _)| i)
            .collect();
        let depths: Vec<usize> = fresh.entries.iter().map(|e| e.depth).collect();
        self.project = Some(fresh);
        self.files.rebuild(outline::Tree::from_depths(depths));
        let row = selected
            .and_then(|path| self.project.as_ref().and_then(|p| p.index_of(&path)))
            .and_then(|i| self.files.row_for(i));
        match row {
            Some(row) => self.files.list.select(Some(row)),
            None => self.select_current_file(),
        }
    }

    fn run_editor(&mut self, terminal: &mut DefaultTerminal) -> Result<()> {
        let Some(path) = self.file.clone() else {
            self.notice = Some("no file to edit".to_string());
            return Ok(());
        };
        let editor = std::env::var("VISUAL")
            .or_else(|_| std::env::var("EDITOR"))
            .unwrap_or_else(|_| "vi".to_string());
        let mut parts = editor.split_whitespace();
        let Some(program) = parts.next() else {
            self.notice = Some("EDITOR is empty".to_string());
            return Ok(());
        };
        let args: Vec<&str> = parts.collect();
        let _ = execute!(io::stdout(), DisableMouseCapture, DisableBracketedPaste);
        ratatui::restore();
        let status = std::process::Command::new(program)
            .args(&args)
            .arg(&path)
            .status();
        *terminal = ratatui::try_init()?;
        execute!(io::stdout(), EnableMouseCapture, EnableBracketedPaste)?;
        terminal.clear()?;
        self.notice = Some(match status {
            Ok(s) if s.success() => {
                self.reload();
                format!("edited with {program}")
            }
            Ok(s) => format!("{program} exited with {s}"),
            Err(err) => format!("cannot run {program}: {err}"),
        });
        Ok(())
    }

    fn open_finder(&mut self) {
        let Some(project) = &self.project else {
            self.notice = Some("open a folder to find files".to_string());
            return;
        };
        self.finder.open(project);
        self.mode = Mode::Finder;
    }

    fn key_finder(&mut self, key: KeyEvent, ctrl: bool) {
        match key.code {
            KeyCode::Esc => self.mode = Mode::View,
            KeyCode::Enter => {
                self.mode = Mode::View;
                let target = self.finder.chosen().and_then(|i| {
                    self.project
                        .as_ref()
                        .map(|p| p.absolute(&p.entries[i].path))
                });
                if let Some(path) = target {
                    self.navigate(Some(path), None);
                    self.focus = Focus::Content;
                }
            }
            KeyCode::Down => self.finder.step(1),
            KeyCode::Up => self.finder.step(-1),
            KeyCode::Char('j') | KeyCode::Char('n') if ctrl => self.finder.step(1),
            KeyCode::Char('k') | KeyCode::Char('p') if ctrl => self.finder.step(-1),
            KeyCode::Backspace => {
                self.finder.query.pop();
                if let Some(project) = &self.project {
                    self.finder.search(project);
                }
            }
            KeyCode::Char(c) if !ctrl => {
                self.finder.query.push(c);
                if let Some(project) = &self.project {
                    self.finder.search(project);
                }
            }
            _ => {}
        }
    }

    fn open_grep(&mut self) {
        let Some(project) = &self.project else {
            self.notice = Some(format!(
                "open a folder to search its files, {} searches this one",
                self.keymap.first(Action::Search)
            ));
            return;
        };
        self.grep.open(project);
        self.mode = Mode::Grep;
    }

    fn key_grep(&mut self, key: KeyEvent, ctrl: bool) {
        match key.code {
            KeyCode::Esc => self.mode = Mode::View,
            KeyCode::Enter => {
                self.mode = Mode::View;
                let Some(project) = &self.project else { return };
                let Some(hit) = self.grep.chosen() else {
                    return;
                };
                let path = project.absolute(&project.entries[hit.entry].path);
                let offset = hit.offset;
                if self.navigate_to(Some(path), None, false) {
                    self.focus = Focus::Content;
                    self.pending_source = Some(offset);
                    self.query = self.grep.query.clone();
                    self.matches = search::find(&self.layout, &self.query);
                    self.current = None;
                    self.grep_jump = true;
                }
            }
            KeyCode::Down => self.grep.step(1),
            KeyCode::Up => self.grep.step(-1),
            KeyCode::Char('j') | KeyCode::Char('n') if ctrl => self.grep.step(1),
            KeyCode::Char('k') | KeyCode::Char('p') if ctrl => self.grep.step(-1),
            KeyCode::Backspace => {
                self.grep.query.pop();
                if let Some(project) = &self.project {
                    self.grep.search(project);
                }
            }
            KeyCode::Char(c) if !ctrl => {
                self.grep.query.push(c);
                if let Some(project) = &self.project {
                    self.grep.search(project);
                }
            }
            _ => {}
        }
    }

    /// After a jump from the folder search, makes the first match at or below the line the
    /// current one, so `n` and `N` go on from there.
    fn land_on_match(&mut self) {
        if !std::mem::take(&mut self.grep_jump) {
            return;
        }
        self.current = self.matches.iter().position(|m| m.line >= self.scroll);
        if let Some(i) = self.current {
            self.scroll_to(self.matches[i].line);
        }
    }

    fn title(&self) -> String {
        match (&self.project, &self.file) {
            (Some(project), Some(file)) => {
                display_path(file.strip_prefix(&project.root).unwrap_or(file))
            }
            (Some(project), None) => project
                .root
                .file_name()
                .map(|n| format!("{}/", n.to_string_lossy()))
                .unwrap_or_default(),
            (None, Some(file)) => file
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
            (None, None) => "stdin".to_string(),
        }
    }

    fn rebuild_files(&mut self) {
        let depths: Vec<usize> = self
            .project
            .as_ref()
            .map(|p| p.entries.iter().map(|e| e.depth).collect())
            .unwrap_or_default();
        self.files.rebuild(outline::Tree::from_depths(depths));
        self.select_current_file();
    }

    fn select_current_file(&mut self) {
        let index = match (&self.project, &self.file) {
            (Some(project), Some(file)) => file
                .strip_prefix(&project.root)
                .ok()
                .and_then(|rel| project.index_of(rel)),
            _ => None,
        };
        if let (Some(project), Some(i)) = (&self.project, index) {
            self.opened.insert(project.entries[i].path.clone());
        }
        self.files.set_active(index);
        let row = index.and_then(|i| self.files.row_for(i));
        self.files.list.select(row);
    }

    fn current_entry(&self) -> Option<usize> {
        let project = self.project.as_ref()?;
        let rel = self.file.as_ref()?.strip_prefix(&project.root).ok()?;
        project.index_of(rel)
    }

    fn reload(&mut self) {
        let Some(path) = self.file.clone() else {
            self.notice = Some("nothing to reload".to_string());
            return;
        };
        match text::read(&path) {
            Ok(text) => {
                self.set_text(&text);
                self.layout_width = 0;
                self.notice = Some(text.notice(&self.title()).unwrap_or("reloaded".to_string()));
            }
            Err(err) => self.notice = Some(format!("reload failed: {err}")),
        }
    }

    fn open_path(&mut self, path: PathBuf) -> bool {
        let editing = self.edit.is_some();
        if editing {
            if self.edit.as_mut().is_some_and(Session::dirty) {
                self.notice = Some(format!(
                    "unsaved changes, {} saves them",
                    self.keymap.first(Action::Save)
                ));
                return false;
            }
            self.edit = None;
        }
        let opened = self.load_path(path);
        if editing && opened {
            self.start_editing();
            if self.split {
                self.preview_version = None;
                self.flush_preview();
            }
        }
        opened
    }

    fn load_path(&mut self, path: PathBuf) -> bool {
        match text::read(&path) {
            Ok(text) => {
                self.remember_here();
                self.set_text(&text);
                self.file = Some(path.clone());
                self.notice = text.notice(&self.title());
                self.layout = Layout::default();
                self.layout_width = 0;
                self.scroll = 0;
                self.link = None;
                self.clear_search();
                self.outline.collapsed.clear();
                if self.project.is_none() {
                    self.watcher = FileWatcher::file(&path).ok();
                }
                self.select_current_file();
                true
            }
            Err(err) => {
                self.notice = Some(format!("cannot open {}: {err}", path.display()));
                false
            }
        }
    }

    fn visit(&self) -> Visit {
        Visit {
            file: self.file.clone(),
            scroll: self.scroll,
        }
    }

    fn navigate(&mut self, file: Option<PathBuf>, anchor: Option<String>) -> bool {
        self.navigate_to(file, anchor, true)
    }

    /// Opens `file`, or stays, and goes to `anchor`, keeping the history. With `resume`, a
    /// file opened without an anchor goes back to where it was left.
    fn navigate_to(&mut self, file: Option<PathBuf>, anchor: Option<String>, resume: bool) -> bool {
        let here = self.visit();
        if let Some(path) = file
            && self.file.as_deref() != Some(path.as_path())
        {
            if !self.open_path(path.clone()) {
                return false;
            }
            if resume && anchor.is_none() && self.edit.is_none() {
                self.resume(&path);
            }
        }
        self.back.push(here);
        self.forward.clear();
        self.link = None;
        self.pending_anchor = anchor;
        true
    }

    fn restore(&mut self, visit: Visit) {
        if visit.file != self.file
            && let Some(path) = visit.file.clone()
            && !self.open_path(path)
        {
            return;
        }
        self.scroll = visit.scroll;
        self.link = None;
    }

    fn go_back(&mut self) {
        let Some(visit) = self.back.pop() else {
            self.notice = Some("nothing to go back to".to_string());
            return;
        };
        let here = self.visit();
        self.forward.push(here);
        self.restore(visit);
    }

    fn go_forward(&mut self) {
        let Some(visit) = self.forward.pop() else {
            self.notice = Some("nothing to go forward to".to_string());
            return;
        };
        let here = self.visit();
        self.back.push(here);
        self.restore(visit);
    }

    fn activate_link(&mut self, index: usize) {
        let Some(link) = self.layout.links.get(index) else {
            return;
        };
        let (url, kind) = (link.url.clone(), link.kind);
        match kind {
            LinkKind::Url => self.follow(&url),
            LinkKind::Wiki => self.follow_wiki(&url),
            LinkKind::Footnote => self.open_footnote(&url),
            LinkKind::Fold => self.toggle_fold(index, &url),
        }
    }

    /// The folder the selected link stands for, when it is one in a directory tree.
    fn tree_focus(&self) -> Option<usize> {
        let link = self.layout.links.get(self.link?)?;
        (link.kind == LinkKind::Fold)
            .then(|| link.url.parse().ok())
            .flatten()
    }

    /// Selects a link, and lays the page out again when that moves a tree's route.
    fn set_link(&mut self, link: Option<usize>) {
        let before = self.tree_focus();
        self.link = link;
        if self.tree_focus() != before {
            self.refresh_layout();
        }
    }

    fn toggle_fold(&mut self, index: usize, url: &str) {
        let Ok(at) = url.parse::<usize>() else {
            return;
        };
        self.link = Some(index);
        if !self.folded.remove(&at) {
            self.folded.insert(at);
        }
        self.refresh_layout();
    }

    /// Lays the page out again at the same width, keeping the selected link.
    fn refresh_layout(&mut self) {
        let width = self.layout_width;
        if width == 0 {
            return;
        }
        let count = self.layout.links.len();
        let kept = self.link.and_then(|i| {
            let link = self.layout.links.get(i)?;
            Some((i, link.kind, link.url.clone()))
        });
        self.layout_width = 0;
        self.ensure_layout(width);
        self.link = kept.and_then(|(i, kind, url)| {
            if self.layout.links.len() == count {
                return Some(i);
            }
            let links = &self.layout.links;
            links.iter().position(|l| l.kind == kind && l.url == url)
        });
    }

    fn open_footnote(&mut self, label: &str) {
        if self.doc.footnotes.iter().any(|n| n.label == label) {
            self.footnote = Some(label.to_string());
            self.mode = Mode::Footnote;
        } else {
            self.notice = Some(format!("no footnote [{label}]"));
        }
    }

    fn follow_wiki(&mut self, target: &str) {
        let (name, anchor) = match target.split_once('#') {
            Some((n, a)) => (n, Some(a.to_string())),
            None => (target, None),
        };
        if name.is_empty() {
            self.navigate(None, anchor);
            return;
        }
        let wanted = wiki_key(name);
        let in_project = self.project.as_ref().and_then(|project| {
            project
                .files()
                .find(|e| {
                    wiki_key(
                        e.name
                            .rsplit_once('.')
                            .map_or(&e.name[..], |(stem, _)| stem),
                    ) == wanted
                        || e.title.as_deref().is_some_and(|t| wiki_key(t) == wanted)
                })
                .map(|e| project.absolute(&e.path))
        });
        let target = in_project.or_else(|| {
            let base = self.base_dir();
            let with_ext = if Path::new(name).extension().is_some() {
                base.join(name)
            } else {
                base.join(format!("{name}.md"))
            };
            with_ext.is_file().then_some(with_ext)
        });
        match target {
            Some(path) => {
                let path = path.canonicalize().unwrap_or(path);
                self.navigate(Some(path), anchor);
            }
            None => self.notice = Some(format!("no page named {name}")),
        }
    }

    fn toggle_images(&mut self) {
        if !self.images.available() {
            self.notice = Some("images need a terminal".to_string());
            return;
        }
        self.images.enabled = !self.images.enabled;
        self.layout_width = 0;
        self.notice = Some(if self.images.enabled {
            format!("images on ({})", self.images.protocol_name())
        } else {
            "images off".to_string()
        });
    }

    fn toggle_front_matter(&mut self) {
        if self.doc.front_matter.is_none() {
            self.notice = Some("no front matter".to_string());
            return;
        }
        self.front_matter = match (self.front_matter, self.front_matter_default) {
            (FrontMatterView::Expanded, FrontMatterView::Expanded) => FrontMatterView::Collapsed,
            (FrontMatterView::Expanded, default) => default,
            _ => FrontMatterView::Expanded,
        };
        self.layout_width = 0;
    }

    fn follow(&mut self, url: &str) {
        if let Some(anchor) = url.strip_prefix('#') {
            self.navigate(None, Some(anchor.to_string()));
            return;
        }
        if let Some(scheme) = url_scheme(url) {
            if SAFE_SCHEMES.contains(&scheme.to_ascii_lowercase().as_str()) {
                self.open_external(url.into());
            } else {
                self.ask_to_open(url.into());
            }
            return;
        }
        let (path_part, anchor) = match url.split_once('#') {
            Some((p, a)) => (p, Some(a.to_string())),
            None => (url, None),
        };
        let base = self
            .file
            .as_deref()
            .and_then(Path::parent)
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."));
        let mut target = base.join(path_part);
        if target.is_dir() {
            let readme = target.join("README.md");
            if readme.is_file() {
                target = readme;
            } else {
                self.notice = Some(format!("{} is a folder", path_part));
                return;
            }
        }
        if !target.exists() {
            self.notice = Some(format!("not found: {path_part}"));
            return;
        }
        if !is_markdown(&target, &self.extensions) {
            self.ask_to_open(target.into());
            return;
        }
        let target = target.canonicalize().unwrap_or(target);
        self.navigate(Some(target), anchor);
    }

    fn ask_to_open(&mut self, target: OsString) {
        self.opening = Some(target);
        self.mode = Mode::Prompt(Prompt::Open);
    }

    fn open_external(&mut self, target: OsString) {
        let name = target.to_string_lossy().into_owned();
        self.notice = Some(match open::that_detached(&target) {
            Ok(()) => format!("opened {name}"),
            Err(err) => format!("cannot open {name}: {err}"),
        });
    }

    fn select_link(&mut self, delta: isize) {
        if self.layout.links.is_empty() {
            self.notice = Some("no links".to_string());
            return;
        }
        let count = self.layout.links.len();
        let next = match self.link {
            Some(i) => (i as isize + delta).rem_euclid(count as isize) as usize,
            None if delta > 0 => self
                .layout
                .links
                .iter()
                .position(|l| l.line >= self.scroll)
                .unwrap_or(0),
            None => self
                .layout
                .links
                .iter()
                .rposition(|l| l.line < self.scroll + self.view_height)
                .unwrap_or(count - 1),
        };
        self.set_link(Some(next));
        let line = self.layout.links[next].line;
        if line < self.scroll || line >= self.scroll + self.view_height {
            self.scroll_to(line);
        }
    }

    /// Copies the selected link's target, or else a code block on screen. Pressing it again
    /// without scrolling moves on to the next block on screen.
    fn yank(&mut self) {
        let selected = self.link.and_then(|i| self.layout.links.get(i));
        if let Some(link) = selected.filter(|l| l.kind != LinkKind::Fold) {
            let url = link.url.clone();
            self.notice = Some(format!("copied {url}"));
            self.clipboard = Some(url);
            return;
        }
        let bottom = self.scroll + self.view_height;
        let on_screen: Vec<usize> = (0..self.layout.code.len())
            .filter(|&i| {
                let lines = &self.layout.code[i].lines;
                lines.start < bottom && lines.end > self.scroll
            })
            .collect();
        if on_screen.is_empty() {
            self.notice = Some(format!(
                "no code block on screen, {} selects a link to copy",
                self.keymap.first(Action::NextLink)
            ));
            return;
        }
        let next = match self.yanked {
            Some((scroll, last)) if scroll == self.scroll => on_screen
                .iter()
                .position(|&i| i == last)
                .map_or(0, |p| (p + 1) % on_screen.len()),
            _ => 0,
        };
        let index = on_screen[next];
        self.yanked = Some((self.scroll, index));
        let block = &self.layout.code[index];
        let text = block.text.trim_end_matches(['\n', '\r']).to_string();
        let count = text.lines().count();
        let mut notice = format!(
            "copied {count} line{}{}",
            if count == 1 { "" } else { "s" },
            block
                .lang
                .as_ref()
                .map(|l| format!(" of {l}"))
                .unwrap_or_default()
        );
        if on_screen.len() > 1 {
            notice.push_str(&format!(
                ", block {} of {} on screen, {} again for the next",
                next + 1,
                on_screen.len(),
                self.keymap.first(Action::Yank)
            ));
        }
        self.notice = Some(notice);
        self.clipboard = Some(text);
    }

    /// What the last copy put on the clipboard, until the event loop sends it.
    pub fn copied(&self) -> Option<&str> {
        self.clipboard.as_deref()
    }

    fn open_entry(&mut self, row: usize) -> bool {
        let Some(r) = self.files.rows.get(row) else {
            return false;
        };
        let Some(project) = &self.project else {
            return false;
        };
        let entry = &project.entries[r.index];
        if entry.is_dir {
            self.files.toggle(row);
            return false;
        }
        let path = project.absolute(&entry.path);
        if self.file.as_deref() != Some(path.as_path()) {
            return self.navigate(Some(path), None);
        }
        true
    }

    fn base_dir(&self) -> PathBuf {
        self.file
            .as_deref()
            .and_then(Path::parent)
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."))
    }

    fn layout_options(&mut self, doc: &Document) -> Options {
        let urls = image_urls(doc);
        let base = self.base_dir();
        let badges = self.images.badges(&badge_urls(doc));
        let options = Options {
            front_matter: self.front_matter,
            images: self.images.sizes(&urls, &base),
            badges,
            ..Options::default()
        };
        if let Some(notice) = self.images.notice.take() {
            self.notice = Some(notice);
        }
        options
    }

    fn ensure_layout(&mut self, content_width: usize) {
        if content_width == self.layout_width {
            return;
        }
        let doc = std::mem::take(&mut self.doc);
        let mut options = self.layout_options(&doc);
        options.folded = self.folded.clone();
        options.tree_focus = self.tree_focus();
        let layout = layout_with(&doc, &self.theme, content_width, &options);
        self.doc = doc;
        self.install_layout(layout, content_width);
    }

    /// Puts a fresh layout on screen, keeping the reading position by its place in the source.
    fn install_layout(&mut self, layout: Layout, content_width: usize) {
        let anchor = self.layout.source_at(self.scroll);
        self.layout = layout;
        self.layout_width = content_width;
        self.link = None;
        let tree = outline::Tree::new(&self.layout.headings);
        self.outline_widest = tree
            .rows(&HashSet::new(), &self.theme.glyphs, None)
            .iter()
            .map(|r| width(&r.prefix) + 2 + width(&self.layout.headings[r.index].text))
            .max()
            .unwrap_or(0);
        self.outline.rebuild(tree);
        if let Some(anchor) = anchor {
            self.scroll = self.layout.line_for_source(anchor);
        }
        if !self.query.is_empty() {
            self.matches = search::find(&self.layout, &self.query);
            self.current = self.current.filter(|&i| i < self.matches.len());
        }
    }

    fn max_scroll(&self) -> usize {
        self.layout.lines.len().saturating_sub(self.view_height)
    }

    fn clamp_scroll(&mut self) {
        self.scroll = self.scroll.min(self.max_scroll());
    }

    fn scroll_by(&mut self, delta: isize) {
        self.scroll = self
            .scroll
            .saturating_add_signed(delta)
            .min(self.max_scroll());
    }

    fn scroll_to(&mut self, line: usize) {
        self.scroll = line
            .saturating_sub(self.view_height / 3)
            .min(self.max_scroll());
    }

    fn active_heading(&self) -> Option<usize> {
        let cutoff = if self.scroll >= self.max_scroll() {
            self.layout.lines.len()
        } else {
            self.scroll + 1
        };
        self.layout.headings.iter().rposition(|h| h.line < cutoff)
    }

    fn panes(&self) -> Vec<Focus> {
        let mut panes = Vec::new();
        if self.files.area.is_some() {
            panes.push(Focus::Files);
        }
        if self.edit.is_some() {
            panes.push(Focus::Editor);
        }
        if self.edit.is_none() || self.preview_area.is_some() {
            panes.push(Focus::Content);
        }
        if self.outline.area.is_some() {
            panes.push(Focus::Outline);
        }
        panes
    }

    fn set_focus(&mut self, focus: Focus) {
        match focus {
            Focus::Outline if self.outline.area.is_some() => {
                self.focus = Focus::Outline;
                if self.outline.list.selected().is_none() {
                    let row = self.active_heading().and_then(|h| self.outline.row_for(h));
                    self.outline.list.select(row.or(Some(0)));
                }
            }
            Focus::Files if self.files.area.is_some() => {
                self.focus = Focus::Files;
                if self.files.list.selected().is_none() {
                    self.files.list.select(Some(0));
                }
            }
            Focus::Editor | Focus::Content
                if self.edit.is_some()
                    && (focus == Focus::Editor || self.preview_area.is_none()) =>
            {
                self.focus = Focus::Editor
            }
            _ => self.focus = Focus::Content,
        }
    }

    fn cycle_focus(&mut self, delta: isize) {
        let panes = self.panes();
        if panes.len() < 2 {
            self.notice = Some("no other pane".to_string());
            return;
        }
        let from = self.focus;
        let index = panes.iter().position(|&p| p == from).unwrap_or(0) as isize;
        let next = (index + delta).rem_euclid(panes.len() as isize) as usize;
        self.set_focus(panes[next]);
        self.tab_chord = Some((from, Instant::now()));
    }

    fn focus_direction(&mut self, from: Focus, code: KeyCode) {
        let panes = self.panes();
        let index = panes.iter().position(|&p| p == from).unwrap_or(0);
        let target = match code {
            KeyCode::Left => panes.get(index.wrapping_sub(1)),
            KeyCode::Right => panes.get(index + 1),
            _ => None,
        };
        self.set_focus(target.copied().unwrap_or(from));
    }

    fn toggle_focus_mode(&mut self) {
        self.focus_mode = !self.focus_mode;
        if self.focus_mode {
            self.focus = Focus::Content;
        }
    }

    fn toggle_files(&mut self) {
        if self.project.is_none() {
            self.notice = Some("open a folder to browse files".to_string());
            return;
        }
        if std::mem::take(&mut self.focus_mode) {
            self.show_files = Some(true);
            return;
        }
        let visible = self.files.area.is_some();
        self.show_files = Some(!visible);
        if visible && self.focus == Focus::Files {
            self.focus = Focus::Content;
        }
    }

    fn toggle_outline(&mut self) {
        if std::mem::take(&mut self.focus_mode) {
            self.show_outline = Some(true);
            return;
        }
        let visible = self.outline.area.is_some();
        self.show_outline = Some(!visible);
        if visible && self.focus == Focus::Outline {
            self.focus = Focus::Content;
        } else if !visible && self.layout.headings.is_empty() {
            self.notice = Some("no headings to outline".to_string());
        }
    }

    fn outline_move(&mut self, delta: isize) {
        if self.outline.rows.is_empty() {
            return;
        }
        let current = self
            .outline
            .selected()
            .or_else(|| self.active_heading().and_then(|h| self.outline.row_for(h)))
            .unwrap_or(0);
        let next = current
            .saturating_add_signed(delta)
            .min(self.outline.rows.len() - 1);
        self.outline_set(next);
    }

    fn outline_set(&mut self, row: usize) {
        if let Some(r) = self.outline.rows.get(row) {
            let line = self.layout.headings[r.index].line;
            self.outline.list.select(Some(row));
            self.scroll = line.min(self.max_scroll());
        }
    }

    fn files_move(&mut self, delta: isize) {
        if self.files.rows.is_empty() {
            return;
        }
        let current = self.files.selected().unwrap_or(0);
        let next = current
            .saturating_add_signed(delta)
            .min(self.files.rows.len() - 1);
        self.files.list.select(Some(next));
    }

    fn panel_collapse(&mut self, focus: Focus) {
        let panel = if focus == Focus::Files {
            &mut self.files
        } else {
            &mut self.outline
        };
        let Some(row) = panel.selected() else { return };
        let r = &panel.rows[row];
        if r.has_children && !r.collapsed {
            panel.toggle(row);
        } else if let Some(parent) = panel.tree.parent(r.index)
            && let Some(parent_row) = panel.row_for(parent)
        {
            if focus == Focus::Files {
                panel.list.select(Some(parent_row));
            } else {
                self.outline_set(parent_row);
            }
        }
    }

    fn panel_expand(&mut self, focus: Focus) -> bool {
        let panel = if focus == Focus::Files {
            &mut self.files
        } else {
            &mut self.outline
        };
        match panel.selected() {
            Some(row) if panel.rows[row].collapsed => panel.toggle(row),
            _ => false,
        }
    }

    pub fn key(&mut self, key: KeyEvent) {
        self.notice = None;
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let in_editor = self.mode == Mode::View && self.focus == Focus::Editor;
        if ctrl && key.code == KeyCode::Char('c') && !in_editor {
            if self.edit.as_mut().is_some_and(Session::dirty) {
                self.mode = Mode::Prompt(Prompt::Quit);
            } else {
                self.quit = true;
            }
            return;
        }
        let chord = self
            .tab_chord
            .take()
            .filter(|(_, at)| at.elapsed() <= TAB_CHORD);
        match self.mode {
            Mode::View if in_editor => self.key_edit(key),
            Mode::View if key.code == KeyCode::Tab => self.cycle_focus(1),
            Mode::View if key.code == KeyCode::BackTab => self.cycle_focus(-1),
            Mode::View if matches!(key.code, KeyCode::Left | KeyCode::Right) && chord.is_some() => {
                self.focus_direction(chord.unwrap().0, key.code)
            }
            Mode::View => match self.focus {
                Focus::Files => self.key_files(key),
                Focus::Outline => self.key_outline(key),
                Focus::Content | Focus::Editor => self.key_view(key),
            },
            Mode::Help => self.key_help(key),
            Mode::Toc => self.key_toc(key),
            Mode::Search => self.key_search(key),
            Mode::Finder => self.key_finder(key, ctrl),
            Mode::Grep => self.key_grep(key, ctrl),
            Mode::Footnote => {
                self.footnote = None;
                self.mode = Mode::View;
            }
            Mode::Prompt(prompt) => self.key_prompt(prompt, key),
        }
    }

    fn key_view(&mut self, key: KeyEvent) {
        let page = self.view_height.max(1) as isize;
        let editing = self.edit.is_some();
        if editing {
            self.driver = Focus::Content;
        }
        match key.code {
            KeyCode::Esc if self.link.is_some() => return self.set_link(None),
            KeyCode::Esc if !self.query.is_empty() => return self.clear_search(),
            KeyCode::Esc if editing => return self.leave_editor(),
            KeyCode::Esc => return self.quit = true,
            KeyCode::Enter if self.link.is_some() => return self.activate_link(self.link.unwrap()),
            _ => {}
        }
        let Some(action) = self.keymap.action(&key) else {
            match key.code {
                KeyCode::Enter => self.scroll_by(1),
                KeyCode::PageDown => self.scroll_by(page),
                KeyCode::PageUp => self.scroll_by(-page),
                KeyCode::Home => self.scroll = 0,
                KeyCode::End => self.scroll = self.max_scroll(),
                _ => {}
            }
            return;
        };
        match action {
            Action::Quit if editing => self.leave_editor(),
            Action::Quit => self.quit = true,
            Action::Edit | Action::Reload if editing => {
                self.notice = Some(format!(
                    "{} saves, Esc leaves the editor first",
                    self.keymap.first(Action::Save)
                ))
            }
            Action::NextLink => self.select_link(1),
            Action::PrevLink => self.select_link(-1),
            Action::Back => self.go_back(),
            Action::Forward => self.go_forward(),
            Action::ScrollDown => self.scroll_by(1),
            Action::ScrollUp => self.scroll_by(-1),
            Action::HalfPageDown => self.scroll_by(page / 2),
            Action::HalfPageUp => self.scroll_by(-page / 2),
            Action::PageDown => self.scroll_by(page),
            Action::PageUp => self.scroll_by(-page),
            Action::Top => self.scroll = 0,
            Action::Bottom => self.scroll = self.max_scroll(),
            Action::Files => self.toggle_files(),
            Action::Outline => self.toggle_outline(),
            Action::Help => {
                self.help_scroll = 0;
                self.mode = Mode::Help;
            }
            Action::FocusRight => {
                if self.outline.area.is_some() {
                    self.set_focus(Focus::Outline);
                }
            }
            Action::Search => {
                self.mode = Mode::Search;
                self.search_origin = self.scroll;
                self.query.clear();
                self.matches.clear();
                self.current = None;
            }
            Action::NextMatch => self.step_match(1),
            Action::PrevMatch => self.step_match(-1),
            Action::Toc => self.open_toc(),
            Action::FocusMode => self.toggle_focus_mode(),
            Action::Finder => self.open_finder(),
            Action::Yank => self.yank(),
            Action::SearchFiles => self.open_grep(),
            Action::Edit => self.edit_request = true,
            Action::Editor => self.start_editing(),
            Action::Split => self.toggle_split(),
            Action::Sync => self.toggle_sync(),
            Action::SplitNarrower => self.resize_split(-5),
            Action::SplitWider => self.resize_split(5),
            Action::Reload => self.reload(),
            Action::Images => self.toggle_images(),
            Action::FrontMatter => self.toggle_front_matter(),
            _ => {}
        }
    }

    fn nav(&self, key: &KeyEvent) -> Option<Nav> {
        match key.code {
            KeyCode::Down => Some(Nav::Down),
            KeyCode::Up => Some(Nav::Up),
            KeyCode::Home => Some(Nav::Top),
            KeyCode::End => Some(Nav::Bottom),
            _ => match self.keymap.action(key)? {
                Action::ScrollDown => Some(Nav::Down),
                Action::ScrollUp => Some(Nav::Up),
                Action::Top => Some(Nav::Top),
                Action::Bottom => Some(Nav::Bottom),
                _ => None,
            },
        }
    }

    fn expands(&self, key: &KeyEvent) -> bool {
        key.code == KeyCode::Right || self.keymap.action(key) == Some(Action::FocusRight)
    }

    fn help_rows(&self) -> usize {
        self.keymap
            .sections()
            .iter()
            .map(|(_, rows)| rows.len() + 2)
            .sum::<usize>()
            .saturating_sub(1)
    }

    fn key_outline(&mut self, key: KeyEvent) {
        let last = self.outline.rows.len().saturating_sub(1);
        if let Some(nav) = self.nav(&key) {
            return match nav {
                Nav::Down => self.outline_move(1),
                Nav::Up => self.outline_move(-1),
                Nav::Top => self.outline_set(0),
                Nav::Bottom => self.outline_set(last),
            };
        }
        if self.expands(&key) {
            if !self.panel_expand(Focus::Outline) {
                self.focus = Focus::Content;
            }
            return;
        }
        match key.code {
            KeyCode::Char(' ') => {
                if let Some(row) = self.outline.selected() {
                    self.outline.toggle(row);
                }
            }
            KeyCode::Left => self.panel_collapse(Focus::Outline),
            KeyCode::Char('-') => self.outline.fold_all(true),
            KeyCode::Char('+') | KeyCode::Char('=') => self.outline.fold_all(false),
            KeyCode::Enter | KeyCode::Esc => self.focus = Focus::Content,
            _ => self.key_view(key),
        }
    }

    fn key_files(&mut self, key: KeyEvent) {
        let last = self.files.rows.len().saturating_sub(1);
        if let Some(nav) = self.nav(&key) {
            return match nav {
                Nav::Down => self.files_move(1),
                Nav::Up => self.files_move(-1),
                Nav::Top => self.files.list.select(Some(0)),
                Nav::Bottom => self.files.list.select(Some(last)),
            };
        }
        if self.expands(&key) {
            if !self.panel_expand(Focus::Files)
                && let Some(row) = self.files.selected()
                && self.open_entry(row)
            {
                self.focus = Focus::Content;
            }
            return;
        }
        match key.code {
            KeyCode::Char(' ') => {
                if let Some(row) = self.files.selected() {
                    self.open_entry(row);
                }
            }
            KeyCode::Enter => {
                if let Some(row) = self.files.selected()
                    && self.open_entry(row)
                {
                    self.focus = Focus::Content;
                }
            }
            KeyCode::Left => self.panel_collapse(Focus::Files),
            KeyCode::Char('-') => self.files.fold_all(true),
            KeyCode::Char('+') | KeyCode::Char('=') => self.files.fold_all(false),
            KeyCode::Char('T') => self.files_titles = !self.files_titles,
            KeyCode::Esc => self.focus = Focus::Content,
            _ => self.key_view(key),
        }
    }

    fn key_help(&mut self, key: KeyEvent) {
        let last = self.help_rows().saturating_sub(1);
        match self.nav(&key) {
            Some(Nav::Down) => self.help_scroll = (self.help_scroll + 1).min(last),
            Some(Nav::Up) => self.help_scroll = self.help_scroll.saturating_sub(1),
            Some(Nav::Top) => self.help_scroll = 0,
            Some(Nav::Bottom) => self.help_scroll = last,
            None => {
                self.help_scroll = 0;
                self.mode = Mode::View;
            }
        }
    }

    fn key_toc(&mut self, key: KeyEvent) {
        let count = self.layout.headings.len();
        let selected = self.toc.selected().unwrap_or(0);
        if let Some(nav) = self.nav(&key) {
            let row = match nav {
                Nav::Down => (selected + 1).min(count - 1),
                Nav::Up => selected.saturating_sub(1),
                Nav::Top => 0,
                Nav::Bottom => count - 1,
            };
            return self.toc.select(Some(row));
        }
        match key.code {
            KeyCode::Esc => self.mode = Mode::View,
            KeyCode::Enter => {
                let line = self.layout.headings[selected].line;
                self.scroll = line.min(self.max_scroll());
                self.mode = Mode::View;
            }
            _ if matches!(self.keymap.action(&key), Some(Action::Quit | Action::Toc)) => {
                self.mode = Mode::View
            }
            _ => {}
        }
    }

    fn key_search(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Esc => {
                self.clear_search();
                self.scroll = self.search_origin;
                self.mode = Mode::View;
            }
            KeyCode::Enter => {
                self.mode = Mode::View;
                if !self.query.is_empty() && self.matches.is_empty() {
                    self.notice = Some("no matches".to_string());
                }
            }
            KeyCode::Backspace => {
                self.query.pop();
                self.update_search();
            }
            KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.query.push(c);
                self.update_search();
            }
            _ => {}
        }
    }

    fn update_search(&mut self) {
        self.matches = if self.query.is_empty() {
            Vec::new()
        } else {
            search::find(&self.layout, &self.query)
        };
        self.current = self
            .matches
            .iter()
            .position(|m| m.line >= self.search_origin)
            .or(if self.matches.is_empty() {
                None
            } else {
                Some(0)
            });
        match self.current {
            Some(i) => self.scroll_to(self.matches[i].line),
            None => self.scroll = self.search_origin,
        }
    }

    fn clear_search(&mut self) {
        self.query.clear();
        self.matches.clear();
        self.current = None;
    }

    fn step_match(&mut self, delta: isize) {
        if self.matches.is_empty() {
            return;
        }
        let len = self.matches.len() as isize;
        let next = match self.current {
            Some(i) => (i as isize + delta).rem_euclid(len),
            None => 0,
        } as usize;
        self.current = Some(next);
        self.scroll_to(self.matches[next].line);
    }

    fn open_toc(&mut self) {
        if self.layout.headings.is_empty() {
            self.notice = Some("no headings".to_string());
            return;
        }
        self.toc.select(self.active_heading().or(Some(0)));
        self.mode = Mode::Toc;
    }

    fn mouse(&mut self, mouse: MouseEvent) {
        let at = Position::new(mouse.column, mouse.row);
        if !matches!(self.mode, Mode::View) {
            return;
        }
        let on_files = self.files.area.is_some_and(|r| r.contains(at));
        if let Some(preview) = self.preview_area.filter(|r| r.contains(at)) {
            return self.mouse_preview(mouse, preview);
        }
        if self.editing() && !on_files && self.mouse_edit(mouse) {
            return;
        }
        if self.editing()
            && on_files
            && matches!(mouse.kind, MouseEventKind::Down(MouseButton::Left))
            && let Some((row, false)) = self.files.row_at(&mouse)
        {
            return self.open_while_editing(row);
        }
        if self.outline.area.is_some_and(|r| r.contains(at)) {
            match mouse.kind {
                MouseEventKind::ScrollDown => self.outline_move(1),
                MouseEventKind::ScrollUp => self.outline_move(-1),
                MouseEventKind::Down(MouseButton::Left) => {
                    if let Some((row, on_marker)) = self.outline.row_at(&mouse) {
                        if on_marker {
                            self.outline.toggle(row);
                            self.focus = Focus::Outline;
                        } else {
                            self.outline_set(row);
                            self.focus = Focus::Content;
                        }
                    }
                }
                _ => {}
            }
        } else if self.files.area.is_some_and(|r| r.contains(at)) {
            match mouse.kind {
                MouseEventKind::ScrollDown => self.files_move(1),
                MouseEventKind::ScrollUp => self.files_move(-1),
                MouseEventKind::Down(MouseButton::Left) => {
                    if let Some((row, on_marker)) = self.files.row_at(&mouse) {
                        self.files.list.select(Some(row));
                        self.focus = Focus::Files;
                        if on_marker {
                            self.files.toggle(row);
                        } else if self.open_entry(row) {
                            self.focus = Focus::Content;
                        }
                    }
                }
                _ => {}
            }
        } else {
            match mouse.kind {
                MouseEventKind::ScrollDown => self.scroll_by(3),
                MouseEventKind::ScrollUp => self.scroll_by(-3),
                MouseEventKind::Down(MouseButton::Left) => {
                    let (x, y) = self.content_origin;
                    if mouse.column < x || mouse.row < y || mouse.column >= x + self.content_cols {
                        return;
                    }
                    let line = self.scroll + (mouse.row - y) as usize;
                    let col = mouse.column - x;
                    if let Some(index) = self
                        .layout
                        .links
                        .iter()
                        .position(|l| l.line == line && l.start <= col && col < l.end)
                    {
                        self.activate_link(index);
                    }
                }
                _ => {}
            }
        }
    }
}

impl App {
    fn open_while_editing(&mut self, row: usize) {
        self.files.list.select(Some(row));
        self.open_entry(row);
    }

    fn mouse_preview(&mut self, mouse: MouseEvent, preview: Rect) {
        match mouse.kind {
            MouseEventKind::ScrollDown => self.scroll_by(3),
            MouseEventKind::ScrollUp => self.scroll_by(-3),
            MouseEventKind::Down(MouseButton::Left) => {
                let line = self.scroll + usize::from(mouse.row - preview.y);
                return self.click_preview(line);
            }
            _ => return,
        }
        self.driver = Focus::Content;
    }
}

fn wiki_key(text: &str) -> String {
    text.trim()
        .to_lowercase()
        .chars()
        .map(|c| if c == ' ' || c == '_' { '-' } else { c })
        .collect()
}
