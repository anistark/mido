use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Text,
    Border,
    Edge,
    /// A connector between tiles, and the frame of a group.
    Line,
    /// Text on a connector.
    Label,
    /// A tile's title, its other text, a divider inside it, and its top and
    /// bottom edge.
    Node,
    Member,
    NodeRule,
    NodeEdge,
    /// A decision tile and its edges.
    Choice,
    ChoiceEdge,
}

/// How boxes are drawn: in ASCII, as the outlines the diagram crates draw, or
/// as filled tiles between the two half-block edges given.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Look {
    Ascii,
    Lines,
    Tiles {
        top: &'static str,
        bottom: &'static str,
    },
}

#[derive(Debug, Clone)]
pub struct Drawing {
    pub rows: Vec<Vec<(Kind, String)>>,
}

struct Tile {
    top: usize,
    left: usize,
    bottom: usize,
    right: usize,
    choice: bool,
}

impl Tile {
    fn holds(&self, y: usize, x: usize) -> bool {
        (self.top..=self.bottom).contains(&y) && (self.left..=self.right).contains(&x)
    }
}

const WIDE: char = '\0';

fn cells(text: &str) -> Vec<Vec<char>> {
    let mut grid: Vec<Vec<char>> = text
        .lines()
        .map(|line| {
            let mut row = Vec::new();
            for ch in line.trim_end().chars() {
                row.push(ch);
                row.extend(std::iter::repeat_n(
                    WIDE,
                    ch.width().unwrap_or(0).saturating_sub(1),
                ));
            }
            row
        })
        .collect();
    while grid.last().is_some_and(Vec::is_empty) {
        grid.pop();
    }
    grid
}

fn compact(grid: &mut Vec<Vec<char>>, ascii: bool) {
    let bar = |c: char| match ascii {
        true => c == '|',
        false => matches!(c, '│' | '┆' | '┊' | '╎'),
    };
    let run = |row: &[char]| row.iter().any(|&c| bar(c)) && row.iter().all(|&c| c == ' ' || bar(c));
    grid.dedup_by(|next, kept| next == kept && run(next));
}

fn tiles(grid: &[Vec<char>]) -> Vec<Tile> {
    let at = |y: usize, x: usize| grid.get(y).and_then(|r| r.get(x)).copied().unwrap_or(' ');
    let level = |c: char| matches!(c, '─' | '┬' | '┴');
    let mut found = Vec::new();
    for (top, row) in grid.iter().enumerate() {
        for (left, &corner) in row.iter().enumerate() {
            if !matches!(corner, '┌' | '╭') {
                continue;
            }
            let mut right = left + 1;
            while level(at(top, right)) {
                right += 1;
            }
            let mut bottom = top + 1;
            while matches!(at(bottom, left), '│' | '<' | '├' | '║' | '(')
                && matches!(at(bottom, right), '│' | '>' | '┤' | '║' | ')')
            {
                bottom += 1;
            }
            let framed = right > left + 1
                && bottom > top + 1
                && matches!(at(top, right), '┐' | '╮')
                && matches!(at(bottom, left), '└' | '╰')
                && matches!(at(bottom, right), '┘' | '╯')
                && (left + 1..right).all(|x| level(at(bottom, x)));
            if !framed {
                continue;
            }
            let mut inside =
                (top + 1..bottom).flat_map(|y| (left + 1..right).map(move |x| at(y, x)));
            let mut labelled = false;
            let alone = inside.all(|c| {
                labelled |= c != ' ' && c != WIDE && classify(c) == Kind::Text;
                !matches!(c, '┌' | '┐' | '└' | '┘' | '╭' | '╮' | '╰' | '╯')
            });
            if alone && labelled {
                found.push(Tile {
                    top,
                    left,
                    bottom,
                    right,
                    choice: at(top + 1, left) == '<',
                });
            }
        }
    }
    found
}

impl Drawing {
    fn from_text(text: &str, ascii: bool) -> Self {
        let mut rows: Vec<Vec<(Kind, String)>> = text
            .lines()
            .map(|line| {
                let mut runs: Vec<(Kind, String)> = Vec::new();
                for ch in line.trim_end().chars() {
                    let kind = if ascii {
                        classify_ascii(ch)
                    } else {
                        classify(ch)
                    };
                    match runs.last_mut() {
                        Some((k, s)) if *k == kind => s.push(ch),
                        _ => runs.push((kind, ch.to_string())),
                    }
                }
                runs
            })
            .collect();
        while rows.last().is_some_and(Vec::is_empty) {
            rows.pop();
        }
        Self { rows }
    }

    fn from_graph(text: &str, look: Look) -> Self {
        let Look::Tiles { top, bottom } = look else {
            let ascii = look == Look::Ascii;
            let mut grid = cells(text);
            compact(&mut grid, ascii);
            let text: Vec<String> = grid
                .iter()
                .map(|row| row.iter().filter(|&&c| c != WIDE).collect())
                .collect();
            return Self::from_text(&text.join("\n"), ascii);
        };
        let mut grid = cells(text);
        compact(&mut grid, false);
        let tiles = tiles(&grid);
        let mut rows = Vec::with_capacity(grid.len());
        for (y, row) in grid.iter().enumerate() {
            let mut runs: Vec<(Kind, String)> = Vec::new();
            for (x, &ch) in row.iter().enumerate() {
                if ch == WIDE {
                    continue;
                }
                let tile = tiles.iter().position(|t| t.holds(y, x));
                let (kind, text) = match tile.map(|i| &tiles[i]) {
                    Some(t) => {
                        let (fill, edge) = match t.choice {
                            true => (Kind::Choice, Kind::ChoiceEdge),
                            false => (Kind::Node, Kind::NodeEdge),
                        };
                        let below = (t.top + 1..y).any(|r| grid[r].get(t.left) == Some(&'├'));
                        if y == t.top {
                            (edge, top.to_string())
                        } else if y == t.bottom {
                            (edge, bottom.to_string())
                        } else if x == t.left || x == t.right {
                            (fill, " ".to_string())
                        } else if classify(ch) == Kind::Border && !t.choice {
                            (Kind::NodeRule, ch.to_string())
                        } else if below && !t.choice {
                            (Kind::Member, ch.to_string())
                        } else {
                            (fill, ch.to_string())
                        }
                    }
                    None => match classify(ch) {
                        Kind::Border => (Kind::Line, ch.to_string()),
                        Kind::Text if ch != ' ' => (Kind::Label, ch.to_string()),
                        kind => (kind, ch.to_string()),
                    },
                };
                let open = tile.is_none() && ch == ' ';
                match runs.last_mut() {
                    Some((k, s)) if *k == kind => s.push_str(&text),
                    Some((k, s))
                        if open
                            && matches!(k, Kind::Label | Kind::Line | Kind::Edge | Kind::Text) =>
                    {
                        s.push_str(&text)
                    }
                    _ => runs.push((kind, text)),
                }
            }
            rows.push(runs);
        }
        Self { rows }
    }

    pub fn width(&self) -> usize {
        self.rows
            .iter()
            .map(|r| r.iter().map(|(_, s)| s.width()).sum())
            .max()
            .unwrap_or(0)
    }

    pub fn plain(&self) -> Vec<String> {
        self.rows
            .iter()
            .map(|r| r.iter().map(|(_, s)| s.as_str()).collect())
            .collect()
    }
}

fn classify(ch: char) -> Kind {
    match ch {
        '▲' | '▼' | '◀' | '▶' | '◄' | '►' | '▴' | '▾' | '◂' | '▸' | '△' | '▽' | '◁' | '▷' | '●'
        | '◉' | '○' | '✕' | '◆' | '◇' => Kind::Edge,
        '\u{2500}'..='\u{257F}' => Kind::Border,
        _ => Kind::Text,
    }
}

fn classify_ascii(ch: char) -> Kind {
    match ch {
        '>' | '<' | '^' => Kind::Edge,
        '+' | '-' | '|' | '=' => Kind::Border,
        _ => Kind::Text,
    }
}

const TIGHT_RANK_SEP: f64 = 30.0;
const FREE_LABEL: usize = 16;

pub fn render(source: &str, max_width: usize, look: Look) -> Option<Drawing> {
    let ascii = look == Look::Ascii;
    let drawing = match mmdflux::detect_diagram(source) {
        Some("sequence") => sequence(source, max_width, look),
        Some(_) => graph(source, max_width, look),
        None => None,
    }
    .or_else(|| {
        let text = if ascii {
            mermaid_text::render_ascii_with_width(source, Some(max_width))
        } else {
            mermaid_text::render_with_width(source, Some(max_width))
        };
        Some(Drawing::from_text(&text.ok()?, ascii))
    })?;
    (drawing.width() > 0).then_some(drawing)
}

fn flux(source: &str, look: Look, tight: bool) -> Option<Drawing> {
    let format = if look == Look::Ascii {
        mmdflux::OutputFormat::Ascii
    } else {
        mmdflux::OutputFormat::Text
    };
    let mut config = mmdflux::RenderConfig::default();
    if tight {
        config.layout.rank_sep = TIGHT_RANK_SEP;
    }
    let text = mmdflux::render_diagram(source, format, &config).ok()?;
    Some(Drawing::from_graph(&text, look))
}

fn graph(source: &str, max_width: usize, look: Look) -> Option<Drawing> {
    let first = flux(source, look, false)?;
    if first.width() <= max_width {
        return Some(first);
    }
    let turned = turn(source);
    let tries = [
        Some((source, true)),
        turned.as_deref().map(|t| (t, false)),
        turned.as_deref().map(|t| (t, true)),
    ];
    tries
        .into_iter()
        .flatten()
        .filter_map(|(source, tight)| flux(source, look, tight))
        .find(|d| d.width() <= max_width)
        .or(Some(first))
}

fn flip(direction: &str) -> Option<&'static str> {
    match direction {
        "LR" | "RL" => Some("TD"),
        "TD" | "TB" | "BT" => Some("LR"),
        _ => None,
    }
}

fn header(source: &str) -> Option<(usize, &str)> {
    let mut at = 0;
    let mut front = false;
    let mut seen = false;
    for line in source.split_inclusive('\n') {
        let start = at;
        at += line.len();
        let text = line.trim();
        if text == "---" && (front || !seen) {
            front = !front;
            seen = true;
        } else if !front && !text.is_empty() && !text.starts_with("%%") {
            return Some((start, line.trim_end()));
        }
    }
    None
}

fn turn(source: &str) -> Option<String> {
    let (at, line) = header(source)?;
    let indent = line.len() - line.trim_start().len();
    let word = line[indent..]
        .split(|c: char| c.is_whitespace() || c == ';')
        .next()?;
    let after = indent + word.len();
    let (range, text) = match word {
        "graph" | "flowchart" => {
            let rest = &line[after..];
            let gap = rest.len() - rest.trim_start().len();
            let len = rest[gap..]
                .find(|c: char| !c.is_ascii_alphabetic())
                .unwrap_or(rest.len() - gap);
            let start = at + after + gap;
            match &rest[gap..gap + len] {
                "" => (at + after..at + after, " LR".to_string()),
                direction => (start..start + len, flip(direction)?.to_string()),
            }
        }
        "classDiagram" | "stateDiagram" | "stateDiagram-v2" => {
            let end = at + line.len();
            statement(source, end)
                .unwrap_or_else(|| Some((end..end, "\n  direction LR".to_string())))?
        }
        _ => return None,
    };
    let mut out = source.to_string();
    out.replace_range(range, &text);
    Some(out)
}

type Edit = (std::ops::Range<usize>, String);

fn statement(source: &str, from: usize) -> Option<Option<Edit>> {
    let mut at = from;
    let mut depth = 0usize;
    for line in source[from..].split_inclusive('\n') {
        let start = at;
        at += line.len();
        if depth == 0
            && let Some(direction) = line.trim().strip_prefix("direction ")
        {
            let direction = direction.trim();
            let offset = start + line.rfind(direction)?;
            return Some(
                flip(direction).map(|to| (offset..offset + direction.len(), to.to_string())),
            );
        }
        depth += line.matches('{').count();
        depth = depth.saturating_sub(line.matches('}').count());
    }
    None
}

fn sequence(source: &str, max_width: usize, look: Look) -> Option<Drawing> {
    let first = flux(source, look, false)?;
    if first.width() <= max_width {
        return Some(first);
    }
    let script = Script::read(source);
    let longest = script.labels.iter().map(|l| l.width).max().unwrap_or(0);
    let mut limits: Vec<usize> = script
        .labels
        .iter()
        .map(|l| l.width.max(FREE_LABEL))
        .filter(|&w| w < longest)
        .collect();
    if longest > FREE_LABEL {
        limits.push(FREE_LABEL);
    }
    limits.sort_unstable();
    limits.dedup();
    let (mut low, mut high) = (0, limits.len());
    let mut best = None;
    while low < high {
        let mid = (low + high) / 2;
        let (short, legend) = script.shorten(source, limits[mid]);
        match flux(&short, look, false).filter(|d| d.width() <= max_width) {
            Some(drawing) => {
                best = Some((drawing, legend));
                low = mid + 1;
            }
            None => high = mid,
        }
    }
    let Some((mut drawing, legend)) = best else {
        return Some(first);
    };
    drawing.rows.push(Vec::new());
    let digits = legend.iter().map(|(n, _)| n.len()).max().unwrap_or(1);
    let room = max_width.saturating_sub(digits + 3).max(1);
    for (number, text) in legend {
        let mut mark = format!(" {number:>digits$}");
        for line in fold(&text, room) {
            drawing.rows.push(vec![
                (
                    Kind::Edge,
                    std::mem::replace(&mut mark, " ".repeat(digits + 1)),
                ),
                (Kind::Text, format!("  {line}")),
            ]);
        }
    }
    Some(drawing)
}

fn fold(text: &str, room: usize) -> Vec<String> {
    let mut lines = vec![String::new()];
    for word in text.split_whitespace() {
        let line = lines.last_mut().expect("one line");
        if line.is_empty() {
            line.push_str(word);
        } else if line.width() + 1 + word.width() <= room {
            line.push(' ');
            line.push_str(word);
        } else {
            lines.push(word.to_string());
        }
    }
    lines
}

struct Label {
    range: std::ops::Range<usize>,
    width: usize,
}

struct Script {
    labels: Vec<Label>,
    numbering: Option<(std::ops::Range<usize>, usize, usize)>,
}

impl Script {
    fn read(source: &str) -> Self {
        let mut script = Self {
            labels: Vec::new(),
            numbering: None,
        };
        let mut at = 0;
        for line in source.split_inclusive('\n') {
            let start = at;
            at += line.len();
            let text = line.trim();
            if let Some(rest) = text.strip_prefix("autonumber") {
                let mut steps = rest.split_whitespace().filter_map(|n| n.parse().ok());
                let first = steps.next().unwrap_or(1);
                let step = steps.next().unwrap_or(1);
                let offset = start + line.find("autonumber").unwrap_or(0);
                script.numbering = Some((offset..offset + text.len(), first, step));
                continue;
            }
            let Some(colon) = line.find(':') else {
                continue;
            };
            let head = line[..colon].trim_start();
            let arrow = ["->", "-x", "-)"].iter().any(|a| head.contains(a));
            let note = head
                .get(..4)
                .is_some_and(|w| w.eq_ignore_ascii_case("note"));
            let label = line[colon + 1..].trim();
            if !arrow || note || label.is_empty() {
                continue;
            }
            let offset = start + colon + 1 + line[colon + 1..].find(label).unwrap_or(0);
            script.labels.push(Label {
                range: offset..offset + label.len(),
                width: label.width(),
            });
        }
        script
    }

    fn shorten(&self, source: &str, limit: usize) -> (String, Vec<(String, String)>) {
        let mut out = source.to_string();
        let mut legend = Vec::new();
        let mut edits: Vec<Edit> = Vec::new();
        let mut moved = 0;
        for (i, label) in self.labels.iter().enumerate() {
            let text = &source[label.range.clone()];
            let number = self
                .numbering
                .as_ref()
                .map(|(_, first, step)| first + i * step);
            if label.width > limit {
                moved += 1;
                let number = number.unwrap_or(moved).to_string();
                edits.push((label.range.clone(), number.clone()));
                legend.push((number, text.to_string()));
            } else if let Some(number) = number {
                edits.push((label.range.clone(), format!("{number}. {text}")));
            }
        }
        if let Some((range, _, _)) = &self.numbering {
            edits.push((range.clone(), String::new()));
        }
        edits.sort_by_key(|(range, _)| std::cmp::Reverse(range.start));
        for (range, text) in edits {
            out.replace_range(range, &text);
        }
        (out, legend)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(source: &str) -> String {
        render(source, 80, Look::Lines)
            .expect("renders")
            .plain()
            .join("\n")
    }

    #[test]
    fn flowchart_top_down_with_branches_and_labels() {
        insta::assert_snapshot!(plain(
            "graph TD\n  A[Start] --> B{Ready?}\n  B -->|yes| C(Go)\n  B -->|no| D[Wait]\n  D --> B\n  C --> E((Done))\n"
        ));
    }

    #[test]
    fn flowchart_left_right_chain_with_fan_out() {
        insta::assert_snapshot!(plain(
            "flowchart LR\n  In --> Parse --> Layout\n  Layout --> Paint & Print\n  Parse -.-> Cache\n"
        ));
    }

    #[test]
    fn sequence_with_notes_blocks_and_numbers() {
        insta::assert_snapshot!(plain(
            "sequenceDiagram\n  autonumber\n  participant A as Alice\n  participant B as Bob\n  A->>B: Hello Bob, how are you?\n  Note right of B: Bob thinks\n  loop every minute\n    B-->>A: Great!\n    A-xB: Ping\n  end\n  Note over A,B: The end\n"
        ));
    }

    #[test]
    fn class_state_and_pie_render_too() {
        insta::assert_snapshot!(
            "class",
            plain(
                "classDiagram\n  class Animal {\n    +String name\n    +speak()\n  }\n  Animal <|-- Dog\n"
            )
        );
        insta::assert_snapshot!(
            "state",
            plain(
                "stateDiagram-v2\n  [*] --> Idle\n  Idle --> Running : start\n  Running --> [*]\n"
            )
        );
        insta::assert_snapshot!(
            "pie",
            plain("pie title Pets\n  \"Dogs\" : 3\n  \"Cats\" : 2\n")
        );
    }

    #[test]
    fn kinds_split_borders_arrows_and_text() {
        let drawing = render("graph LR\n  A[Read] --> B[Render]\n", 80, Look::Lines).unwrap();
        let kinds: Vec<Kind> = drawing.rows.iter().flatten().map(|(k, _)| *k).collect();
        assert!(
            kinds.contains(&Kind::Border)
                && kinds.contains(&Kind::Edge)
                && kinds.contains(&Kind::Text)
        );
    }

    #[test]
    fn unknown_or_broken_input_falls_back() {
        assert!(render("zzzDiagram\n  a -> b\n", 80, Look::Lines).is_none());
        assert!(render("", 80, Look::Lines).is_none());
        assert!(render("graph TD\n", 80, Look::Lines).is_none());
    }

    const CHAIN: &str = "graph LR\n  A[Markdown] --> B[Parse]\n  B --> C[Document]\n  C --> D[Layout]\n  D --> E{Target}\n  E -->|viewer| F[Paint]\n  E -->|pipe| G[Print]\n";

    #[test]
    fn a_flowchart_too_wide_for_the_page_turns_to_fit() {
        let wide = render(CHAIN, 200, Look::Lines).unwrap();
        assert!(wide.width() > 100 && wide.rows.len() < 12);
        let tight = render(CHAIN, 120, Look::Lines).unwrap();
        assert!(tight.width() <= 120 && tight.rows.len() < 12);
        let turned = render(CHAIN, 72, Look::Lines).unwrap();
        assert!(turned.width() <= 72 && turned.rows.len() > 30);
        let text = turned.plain().join("\n");
        assert!(text.contains("Markdown") && text.contains("viewer") && text.contains("Print"));

        let fan = "graph TD\n  Root --> Alpha & Bravo & Charlie & Delta & Echo & Foxtrot & Golf & Hotel\n";
        assert!(render(fan, 200, Look::Lines).unwrap().width() > 72);
        assert!(render(fan, 72, Look::Lines).unwrap().width() <= 72);

        let long = format!("graph LR\n  A[{}] --> B\n", "word ".repeat(30));
        assert!(render(&long, 72, Look::Lines).unwrap().width() > 72);
    }

    #[test]
    fn turning_reads_the_direction_where_each_type_keeps_it() {
        assert_eq!(
            turn("graph LR\n  A --> B\n").unwrap(),
            "graph TD\n  A --> B\n"
        );
        assert_eq!(
            turn("flowchart TB; A --> B").unwrap(),
            "flowchart LR; A --> B"
        );
        assert_eq!(
            turn("flowchart\n  A --> B\n").unwrap(),
            "flowchart LR\n  A --> B\n"
        );
        assert_eq!(
            turn("---\ntitle: T\n---\n%% note\n  graph RL\n  A --> B\n").unwrap(),
            "---\ntitle: T\n---\n%% note\n  graph TD\n  A --> B\n"
        );
        assert_eq!(
            turn("stateDiagram-v2\n  [*] --> A\n").unwrap(),
            "stateDiagram-v2\n  direction LR\n  [*] --> A\n"
        );
        assert_eq!(
            turn("stateDiagram-v2\n  state A {\n    direction LR\n  }\n  direction LR\n").unwrap(),
            "stateDiagram-v2\n  state A {\n    direction LR\n  }\n  direction TD\n"
        );
        assert_eq!(
            turn("classDiagram\n  direction RL\n  A <|-- B\n").unwrap(),
            "classDiagram\n  direction TD\n  A <|-- B\n"
        );
        assert!(turn("sequenceDiagram\n  A->>B: Hi\n").is_none());
        assert!(turn("graph sideways\n  A --> B\n").is_none());
    }

    #[test]
    fn class_and_state_diagrams_turn_too() {
        let class = "classDiagram\n  Animal <|-- Dog\n  Animal <|-- Cat\n  Animal <|-- Horse\n  Animal <|-- Parrot\n  Animal <|-- Goldfish\n  Animal <|-- Salamander\n  Animal <|-- Hedgehog\n";
        assert!(render(class, 200, Look::Lines).unwrap().width() > 72);
        assert!(render(class, 72, Look::Lines).unwrap().width() <= 72);
        let state = "stateDiagram-v2\n  direction LR\n  [*] --> Reading\n  Reading --> Editing\n  Editing --> Saving\n  Saving --> Reviewing\n  Reviewing --> Publishing\n  Publishing --> [*]\n";
        assert!(render(state, 200, Look::Lines).unwrap().width() > 72);
        assert!(render(state, 72, Look::Lines).unwrap().width() <= 72);
    }

    #[test]
    fn a_wide_sequence_moves_its_long_labels_to_a_legend() {
        let source = "sequenceDiagram\n  participant U as User\n  participant V as Viewer\n  participant L as Layout\n  U->>V: press Enter on a folder in the directory tree\n  V->>L: lay out again with the fold and keep the selected link\n  Note over V,L: a note stays\n  L-->>V: lines and links\n  V-->>U: redraw\n";
        assert!(render(source, 200, Look::Lines).unwrap().width() > 72);
        let drawing = render(source, 72, Look::Lines).unwrap();
        assert!(drawing.width() <= 72);
        insta::assert_snapshot!(drawing.plain().join("\n"));
        let marks: Vec<&str> = drawing
            .rows
            .iter()
            .filter(|r| r.len() == 2 && r[0].0 == Kind::Edge && r[1].0 == Kind::Text)
            .map(|r| r[0].1.trim())
            .collect();
        assert_eq!(marks, ["1", "2"]);
    }

    #[test]
    fn a_legend_keeps_the_numbers_a_diagram_already_counts_with() {
        let source = "sequenceDiagram\n  autonumber 10 5\n  A->>B: short\n  B->>C: a label that is much too long to sit between two lifelines\n  C-->>A: done\n";
        let text = render(source, 60, Look::Lines).unwrap().plain().join("\n");
        assert!(
            text.contains("10. short") && text.contains("20. done"),
            "{text}"
        );
        assert!(
            text.contains(" 15  a label that is much too long"),
            "{text}"
        );
        assert!(!text.contains("16"), "{text}");
    }

    #[test]
    fn a_legend_line_wraps_under_its_text() {
        let source = "sequenceDiagram\n  A->>B: one two three four five six seven eight nine ten eleven twelve thirteen\n";
        let rows = render(source, 44, Look::Lines).unwrap().plain();
        let at = rows.iter().position(|r| r.starts_with(" 1  one")).unwrap();
        assert!(rows[at + 1].starts_with("    ") && rows[at + 1].trim().len() > 3);
        assert!(rows.iter().all(|r| r.width() <= 44));
    }

    const TILES: Look = Look::Tiles {
        top: "▄",
        bottom: "▀",
    };

    fn kinds(drawing: &Drawing, text: &str) -> Vec<Kind> {
        drawing
            .rows
            .iter()
            .flatten()
            .filter(|(_, s)| s.contains(text))
            .map(|(k, _)| *k)
            .collect()
    }

    #[test]
    fn a_run_of_connector_rows_collapses_to_one() {
        let source = "graph TD\n  A[Start] --> B[End]\n";
        for look in [Look::Lines, Look::Ascii, TILES] {
            let rows = render(source, 80, look).unwrap().plain();
            let bars = rows
                .iter()
                .filter(|r| matches!(r.trim(), "│" | "|"))
                .count();
            assert_eq!(bars, 1, "{rows:#?}");
        }
        let chart = "xychart-beta\n  x-axis [a, b, c]\n  y-axis 0 --> 10\n  line [1, 9, 4]\n";
        if let Some(lines) = render(chart, 80, Look::Lines) {
            assert_eq!(lines.plain(), render(chart, 80, TILES).unwrap().plain());
        }
    }

    #[test]
    fn boxes_become_tiles_with_half_block_edges() {
        let drawing = render(
            "graph TD\n  A[Start] --> B{Ready?}\n  B -->|yes| C(Go)\n  B -->|no| D[(Store)]\n  D --> E[[Sub]]\n",
            80,
            TILES,
        )
        .unwrap();
        insta::assert_snapshot!(drawing.plain().join("\n"));
        assert_eq!(kinds(&drawing, "Start"), [Kind::Node]);
        assert_eq!(kinds(&drawing, "Ready?"), [Kind::Choice]);
        assert_eq!(kinds(&drawing, "Go"), [Kind::Node]);
        assert_eq!(kinds(&drawing, "Store"), [Kind::Node]);
        assert_eq!(kinds(&drawing, "Sub"), [Kind::Node]);
        assert_eq!(kinds(&drawing, "yes"), [Kind::Label]);
        assert!(!kinds(&drawing, "▄").is_empty());
        assert!(
            kinds(&drawing, "▄")
                .iter()
                .all(|k| matches!(k, Kind::NodeEdge | Kind::ChoiceEdge))
        );
        assert_eq!(
            kinds(&drawing, "▼"),
            vec![Kind::Edge; kinds(&drawing, "▼").len()]
        );
        assert!(kinds(&drawing, "│").iter().all(|k| *k == Kind::Line));
        let text = drawing.plain().join("\n");
        assert!(
            !text.contains("│ Start") && !text.contains('╭') && !text.contains('<'),
            "{text}"
        );
        assert_eq!(
            drawing.width(),
            render("graph TD\n  A[Start] --> B{Ready?}\n  B -->|yes| C(Go)\n  B -->|no| D[(Store)]\n  D --> E[[Sub]]\n", 80, Look::Lines).unwrap().width()
        );
    }

    #[test]
    fn a_class_tile_keeps_its_dividers_and_a_group_keeps_its_frame() {
        let class = render(
            "classDiagram\n  class Animal {\n    +String name\n    +speak()\n  }\n  Animal <|-- Dog\n",
            80,
            TILES,
        )
        .unwrap();
        assert_eq!(kinds(&class, "Animal"), [Kind::Node]);
        assert_eq!(kinds(&class, "+speak()"), [Kind::Member]);
        assert!(kinds(&class, "──").contains(&Kind::NodeRule));
        assert!(!class.plain().join("\n").contains('├'));

        let group = render(
            "flowchart LR\n  subgraph Core\n    P[Parse] --> L[Layout]\n  end\n  L --> V[Viewer]\n",
            80,
            TILES,
        )
        .unwrap();
        let text = group.plain().join("\n");
        assert!(text.contains('┌') && text.contains('┘'), "{text}");
        assert_eq!(kinds(&group, "Parse"), [Kind::Node]);
        assert_eq!(kinds(&group, "Core"), [Kind::Label]);
    }

    #[test]
    fn a_sequence_draws_its_participants_and_notes_as_tiles() {
        let drawing = render(
            "sequenceDiagram\n  participant A as Alice\n  participant B as Bob\n  A->>B: Hello\n  Note over A,B: Both wait\n  B-->>A: Hi\n",
            80,
            TILES,
        )
        .unwrap();
        assert_eq!(kinds(&drawing, "Alice"), [Kind::Node]);
        assert_eq!(kinds(&drawing, "Both wait"), [Kind::Node]);
        assert!(kinds(&drawing, "Hello").iter().all(|k| *k == Kind::Label));
        insta::assert_snapshot!(drawing.plain().join("\n"));
    }

    #[test]
    fn ascii_drawings_stay_ascii() {
        for (source, framed) in [
            ("graph LR\n  A[Read] --> B[Render]\n", true),
            ("sequenceDiagram\n  A->>B: Hi\n", true),
            ("pie title Pets\n  \"Dogs\" : 3\n", false),
        ] {
            let drawing = render(source, 80, Look::Ascii).expect("renders");
            let text = drawing.plain().join("\n");
            assert!(text.is_ascii(), "{text}");
            let bordered = drawing
                .rows
                .iter()
                .flatten()
                .any(|(k, _)| *k == Kind::Border);
            assert_eq!(bordered, framed, "{text}");
        }
    }
}
