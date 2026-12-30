use std::collections::HashMap;

use mido::markdown::parse;
use mido::render::badge::BadgeText;
use mido::render::glyphs::Glyphs;
use mido::render::layout::{FrontMatterView, ImageSizes, Options, layout, layout_with};
use mido::render::theme::{ColorMode, Theme};
use mido::render::wrap::LinkKind;
use ratatui::style::{Color, Modifier};
use unicode_width::UnicodeWidthStr;

fn span<'a>(out: &'a mido::render::layout::Layout, content: &str) -> &'a ratatui::text::Span<'a> {
    out.lines
        .iter()
        .flat_map(|line| line.spans.iter())
        .find(|span| span.content == content)
        .unwrap_or_else(|| panic!("no span {content:?}"))
}

fn render(name: &str, width: usize) -> Vec<String> {
    let text = std::fs::read_to_string(format!("tests/fixtures/{name}.md")).unwrap();
    layout(&parse(&text), &Theme::dark(), width).plain_lines()
}

#[test]
fn snapshots_at_60_columns() {
    for name in [
        "basic",
        "lists",
        "tables",
        "quotes",
        "code",
        "rich",
        "trees",
        "containers",
    ] {
        insta::assert_snapshot!(name, render(name, 60).join("\n"));
    }
}

#[test]
fn directory_trees_draw_like_the_panels_and_copy_as_source() {
    let text = std::fs::read_to_string("tests/fixtures/trees.md").unwrap();
    let doc = parse(&text);
    let out = layout(&doc, &Theme::dark(), 60);
    let plain = out.plain_lines().join("\n");
    for row in ["▾ app/", "├─▾ src/", "│ ╰─▸ render/", "╰─○ README.md"] {
        assert!(plain.contains(row), "missing {row:?}:\n{plain}");
    }
    assert!(plain.contains("○ main.rs   # the entry point"), "{plain}");
    assert!(plain.contains("  output.txt"), "{plain}");
    assert!(
        out.code[0].text.contains("├── src/"),
        "copying gives the source"
    );

    let ascii = Theme::dark().with_glyphs(Glyphs::ASCII);
    let plain = layout(&doc, &ascii, 60).plain_lines().join("\n");
    assert!(plain.is_ascii(), "{plain}");
    assert!(
        plain.contains("|-v src/") && plain.contains("`-o c.md"),
        "{plain}"
    );
}

#[test]
fn rich_content_links_and_front_matter() {
    let text = std::fs::read_to_string("tests/fixtures/rich.md").unwrap();
    let doc = parse(&text);
    let out = layout(&doc, &Theme::dark(), 60);
    let kinds: Vec<(LinkKind, &str)> = out.links.iter().map(|l| (l.kind, l.url.as_str())).collect();
    assert!(
        kinds.contains(&(LinkKind::Wiki, "Getting Started")),
        "{kinds:?}"
    );
    assert!(
        kinds.contains(&(LinkKind::Wiki, "keys#reading")),
        "{kinds:?}"
    );
    assert!(kinds.contains(&(LinkKind::Footnote, "1")), "{kinds:?}");
    let plain = out.plain_lines().join("\n");
    assert!(
        plain.starts_with("▸  title  Rich content   tags  demo"),
        "{plain}"
    );
    assert!(
        plain.contains(" crates.io   docs  anistark.github.io/mido   CI "),
        "{plain}"
    );
    assert!(
        kinds.contains(&(LinkKind::Url, "https://crates.io/crates/mido")),
        "{kinds:?}"
    );
    let chip = span(&out, " anistark.github.io/mido ");
    assert_eq!(chip.style.bg, Some(Color::Rgb(0x2e, 0xa4, 0x4f)));
    assert_eq!(chip.style.fg, Some(Theme::dark().fg), "light text on green");
    let name = span(&out, " docs ");
    assert_eq!(name.style, Theme::dark().label());
    assert!(plain.contains("● Note") && plain.contains("▲ Warning"));
    assert!(plain.contains("🎉") && plain.contains("$e = mc^2$"));
    assert!(plain.contains("■ A tiny square (images/tiny.png)"));

    let expanded = layout_with(
        &doc,
        &Theme::dark(),
        60,
        &Options {
            front_matter: FrontMatterView::Expanded,
            images: None,
            badges: HashMap::new(),
            ..Options::default()
        },
    );
    let plain = expanded.plain_lines().join("\n");
    assert!(
        plain.contains("▾ front matter") && plain.contains("title: Rich content"),
        "{plain}"
    );
    let hidden = layout_with(
        &doc,
        &Theme::dark(),
        60,
        &Options {
            front_matter: FrontMatterView::Hidden,
            images: None,
            badges: HashMap::new(),
            ..Options::default()
        },
    );
    assert!(!hidden.plain_lines().join("\n").contains("front matter"));
}

#[test]
fn badges_take_fetched_values_and_mono_brackets() {
    let text = std::fs::read_to_string("tests/fixtures/rich.md").unwrap();
    let doc = parse(&text);
    let mut badges = HashMap::new();
    badges.insert(
        "https://img.shields.io/crates/v/mido".to_string(),
        BadgeText {
            label: "crates.io".to_string(),
            value: Some("v0.4.0".to_string()),
            color: Some((0xdf, 0xb3, 0x17)),
            ..BadgeText::default()
        },
    );
    let out = layout_with(
        &doc,
        &Theme::dark(),
        60,
        &Options {
            front_matter: FrontMatterView::Collapsed,
            images: None,
            badges,
            ..Options::default()
        },
    );
    let plain = out.plain_lines().join("\n");
    assert!(plain.contains(" crates.io  v0.4.0 "), "{plain}");
    let chip = span(&out, " v0.4.0 ");
    assert_eq!(chip.style.bg, Some(Color::Rgb(0xdf, 0xb3, 0x17)));
    assert_eq!(
        chip.style.fg,
        Some(Theme::dark().h1_fg),
        "dark text on yellow"
    );

    let mono = layout(&doc, &Theme::dark().with_mode(ColorMode::Mono), 60);
    let plain = mono.plain_lines().join("\n");
    assert!(
        plain.starts_with("▸ [title: Rich content] [tags: demo]"),
        "{plain}"
    );
    assert!(
        plain.contains("[crates.io] [docs: anistark.github.io/mido] [CI]"),
        "{plain}"
    );
}

#[test]
fn images_reserve_rows_when_sizes_are_known() {
    let text = std::fs::read_to_string("tests/fixtures/rich.md").unwrap();
    let doc = parse(&text);
    let mut sizes = HashMap::new();
    sizes.insert("images/tiny.png".to_string(), (400u32, 200u32));
    let out = layout_with(
        &doc,
        &Theme::dark(),
        60,
        &Options {
            front_matter: FrontMatterView::Collapsed,
            images: Some(ImageSizes {
                font: (10, 20),
                sizes,
            }),
            badges: HashMap::new(),
            ..Options::default()
        },
    );
    assert_eq!(out.images.len(), 1);
    let slot = &out.images[0];
    assert_eq!((slot.cols, slot.rows), (40, 10));
    let lines = out.plain_lines();
    for (row, line) in lines
        .iter()
        .enumerate()
        .skip(slot.line)
        .take(slot.rows as usize)
    {
        assert!(
            line.trim().is_empty(),
            "row {row} should be reserved: {line:?}"
        );
    }
    assert!(lines[slot.line + slot.rows as usize].contains("A tiny square"));
    assert!(!lines.join("\n").contains("(images/tiny.png)"));
}

#[test]
fn lines_never_exceed_the_width() {
    for name in ["basic", "lists", "tables", "quotes", "code"] {
        for width in [20, 33, 47, 80, 120] {
            for line in render(name, width) {
                assert!(
                    line.width() <= width,
                    "{name} at {width}: {line:?} is {} wide",
                    line.width()
                );
            }
        }
    }
}

#[test]
fn headings_index_points_at_their_lines() {
    let text = std::fs::read_to_string("tests/fixtures/basic.md").unwrap();
    let out = layout(&parse(&text), &Theme::dark(), 80);
    assert_eq!(out.headings.len(), 6);
    assert_eq!(out.headings[0].level, 1);
    assert_eq!(out.headings[0].text, "Basic document");
    let lines = out.plain_lines();
    assert!(lines[out.headings[1].line].contains("Second level"));
}

#[test]
fn source_map_round_trips() {
    let text = std::fs::read_to_string("tests/fixtures/lists.md").unwrap();
    let doc = parse(&text);
    let wide = layout(&doc, &Theme::dark(), 100);
    let narrow = layout(&doc, &Theme::dark(), 30);
    let anchor = wide.source_at(8).unwrap();
    let line = narrow.line_for_source(anchor);
    assert_eq!(narrow.source_at(line), Some(anchor));
}

#[test]
fn links_and_anchors_are_indexed() {
    let text = std::fs::read_to_string("tests/fixtures/basic.md").unwrap();
    let out = layout(&parse(&text), &Theme::dark(), 60);
    let lines = out.plain_lines();
    let link = out
        .links
        .iter()
        .find(|l| l.url == "https://example.com/docs")
        .expect("link indexed");
    let shown = &lines[link.line][..];
    let cols: String = shown
        .chars()
        .scan(0usize, |col, c| {
            let start = *col;
            *col += unicode_width::UnicodeWidthChar::width(c).unwrap_or(0);
            Some((start, c))
        })
        .filter(|(col, _)| (link.start as usize..link.end as usize).contains(col))
        .map(|(_, c)| c)
        .collect();
    assert_eq!(cols, "▐link↗▌");
    assert!(
        out.links.iter().any(|l| l.url == "https://example.com"),
        "autolink indexed"
    );
    assert!(out.link_at(link.line, link.start).is_some());
    assert!(
        out.link_at(link.line, link.end).is_none()
            || out.link_at(link.line, link.end).unwrap().url != link.url
    );

    assert_eq!(out.headings[1].slug, "second-level");
    assert_eq!(
        out.line_for_anchor("#Second-Level".trim_start_matches('#')),
        Some(out.headings[1].line)
    );
    assert_eq!(out.line_for_anchor("nope"), None);
}

#[test]
fn links_inside_table_cells_are_indexed() {
    let md = "| Name | Where |\n|---|---|\n| mido | see the [docs](guide/docs.md) |\n";
    let out = layout(&parse(md), &Theme::dark(), 60);
    let link = out
        .links
        .iter()
        .find(|l| l.url == "guide/docs.md")
        .expect("table link indexed");
    let row = &out.plain_lines()[link.line];
    let text: String = row
        .chars()
        .scan(0usize, |col, c| {
            let start = *col;
            *col += unicode_width::UnicodeWidthChar::width(c).unwrap_or(0);
            Some((start, c))
        })
        .filter(|(col, _)| (link.start as usize..link.end as usize).contains(col))
        .map(|(_, c)| c)
        .collect();
    assert!(
        text.starts_with("▐docs▌"),
        "link columns should cover the link text: {text:?} in {row:?}"
    );
    assert!(out.link_at(link.line, link.start).is_some());
}

#[test]
fn a_table_that_does_not_fit_shows_its_links_without_their_urls() {
    let md = "| Run | What ran | Results |\n|---|---|---|\n\
        | v0.1 | Four models in one harness, snapshot and preview, all eight tasks and three samples of each | \
        [Leaderboard](https://example.com/userscript-arena/leaderboard/) and \
        [Explorer](https://example.com/userscript-arena/explorer/?exp=v0.1) |\n";
    let out = layout(&parse(md), &Theme::dark(), 80);
    let lines = out.plain_lines();
    assert!(lines.iter().all(|l| !l.contains("https://")));
    assert!(lines.iter().any(|l| l.contains("▐Leaderboard↗▌ and")));
    assert!(
        lines
            .iter()
            .any(|l| l.contains("Four models in one harness,"))
    );
    assert!(lines.iter().all(|l| l.width() <= 80));
    let urls: Vec<&str> = out.links.iter().map(|l| l.url.as_str()).collect();
    assert!(urls.contains(&"https://example.com/userscript-arena/leaderboard/"));
    assert!(urls.contains(&"https://example.com/userscript-arena/explorer/?exp=v0.1"));

    let fits = "| Name | Where |\n|---|---|\n| mido | the [docs](guide/docs.md) |\n";
    let lines = layout(&parse(fits), &Theme::dark(), 80).plain_lines();
    assert!(lines.iter().any(|l| l.contains("▐docs▌ (guide/docs.md)")));

    let bare = "| Text | Link |\n|---|---|\n\
        | Four models in one harness, snapshot and preview, all eight tasks | \
        <https://example.com/userscript-arena/leaderboard/> |\n";
    let lines = layout(&parse(bare), &Theme::dark(), 60).plain_lines();
    assert!(lines.iter().any(|l| l.contains("https://")));
    assert!(lines.iter().any(|l| l.contains("Four models in one")));
}

#[test]
fn link_text_is_a_pill_that_keeps_its_ends_when_it_wraps() {
    let md = "Read [the getting started guide](https://x.y/start) and [[Themes]] first.\n";
    let out = layout(&parse(md), &Theme::dark(), 24);
    assert_eq!(
        out.plain_lines(),
        [
            "Read ▐the getting",
            "started guide↗▌",
            "(https://x.y/start) and",
            "▐Themes▌ first."
        ]
    );
    let band = Theme::dark().link_text().bg;
    assert!(band.is_some());
    assert_eq!(span(&out, "the getting").style.bg, band);
    assert_eq!(span(&out, "▐").style.fg, band);
    assert_eq!(span(&out, "▐").style.bg, None);

    let mono = Theme::dark().with_mode(ColorMode::Mono);
    let out = layout(&parse(md), &mono, 80);
    assert_eq!(
        out.plain_lines(),
        ["Read the getting started guide↗ (https://x.y/start) and Themes first."]
    );
    let text = span(&out, "the getting started guide");
    assert!(text.style.add_modifier.contains(Modifier::UNDERLINED));

    let ascii = Theme::dark().with_glyphs(Glyphs::ASCII);
    let lines = layout(&parse(md), &ascii, 80).plain_lines();
    assert_eq!(
        lines,
        ["Read  the getting started guide>  (https://x.y/start) and  Themes  first."]
    );
}

#[test]
fn only_a_link_that_leaves_mido_ends_with_the_mark() {
    let md =
        "[web](https://x.y) [mail](mailto:a@b.c) [file](guide/start.md) [top](#top) [[Wiki]]\n";
    let lines = layout(&parse(md), &Theme::dark(), 100).plain_lines();
    assert_eq!(
        lines,
        ["▐web↗▌ (https://x.y) ▐mail↗▌ (mailto:a@b.c) ▐file▌ (guide/start.md) ▐top▌ (#top) ▐Wiki▌"]
    );
}

#[test]
fn directory_trees_fold_and_light_the_route_to_a_folder() {
    let md = "```\napp/\n├── src/\n│   ├── render/\n│   │   └── tree.rs\n│   └── main.rs\n└── README.md\n```\n";
    let doc = parse(md);
    let open = layout(&doc, &Theme::dark(), 40);
    let folds: Vec<&mido::render::layout::Link> = open
        .links
        .iter()
        .filter(|l| l.kind == LinkKind::Fold)
        .collect();
    assert_eq!(folds.len(), 3, "app, src and render fold");
    let render = folds[2];
    assert!(open.plain_lines()[render.line].contains("▾ render/"));

    let options = Options {
        folded: [render.url.parse().unwrap()].into(),
        ..Options::default()
    };
    let lines = layout_with(&doc, &Theme::dark(), 40, &options).plain_lines();
    assert!(lines.iter().any(|l| l.contains("│ ├─▸ render/")));
    assert!(lines.iter().all(|l| !l.contains("tree.rs")));
    assert!(lines.iter().any(|l| l.contains("main.rs")));

    let options = Options {
        tree_focus: render.url.parse().ok(),
        ..Options::default()
    };
    let lit = layout_with(&doc, &Theme::dark(), 40, &options);
    let accent = Theme::dark().accent().fg;
    let on_route = |line: usize| lit.lines[line].spans.iter().any(|s| s.style.fg == accent);
    assert!(on_route(render.line));
    assert!(on_route(render.line - 1), "the route runs down from src");
    assert!(!on_route(render.line + 1), "and stops at the folder");
    assert!(
        open.lines
            .iter()
            .all(|l| l.spans.iter().all(|s| s.style.fg != accent))
    );
}

#[test]
fn mermaid_blocks_become_diagrams_or_fall_back() {
    let md = "```mermaid\ngraph LR\n  A[Read] --> B[Render]\n```\n\n```mermaid\nzzzDiagram\n  a -> b\n```\n";
    let out = layout(&parse(md), &Theme::dark(), 80);
    let text = out.plain_lines().join("\n");
    assert!(
        text.contains("▄") && (text.contains("►") || text.contains("▶")),
        "flowchart should be drawn:\n{text}"
    );
    assert!(
        !text.contains("A[Read]"),
        "drawn diagrams do not show their source:\n{text}"
    );
    assert!(
        text.contains("zzzDiagram"),
        "unsupported diagrams keep their source:\n{text}"
    );
    let narrow = layout(&parse(md), &Theme::dark(), 24);
    let narrow_text = narrow.plain_lines().join("\n");
    assert!(
        narrow_text.contains("  Read  ") && narrow_text.contains("▼"),
        "a drawing too wide for the page turns to fit:\n{narrow_text}"
    );
    assert!(narrow.plain_lines().iter().all(|l| l.width() <= 24));
    let tiny = layout(&parse(md), &Theme::dark(), 16);
    let tiny_text = tiny.plain_lines().join("\n");
    assert!(
        tiny_text.contains("A[Read]"),
        "a drawing that fits no way falls back to source:\n{tiny_text}"
    );
}

#[test]
fn diagram_boxes_are_tiles_in_color_and_outlines_without() {
    let md = "```mermaid\ngraph TD\n  A[Read] --> B{Ready?}\n  B -->|yes| C[Render]\n```\n";
    let theme = Theme::dark();
    let out = layout(&parse(md), &theme, 60);
    let span = |text: &str| {
        out.lines
            .iter()
            .flat_map(|l| l.spans.iter())
            .find(|s| s.content.contains(text))
            .unwrap_or_else(|| panic!("no span with {text}"))
    };
    let node = span("Read");
    assert_eq!(node.style.bg, Some(theme.node_bg));
    assert!(node.style.add_modifier.contains(Modifier::BOLD));
    assert_eq!(span("▄").style.fg, Some(theme.node_bg));
    assert_eq!(span("▄").style.bg, Some(theme.code_bg));
    assert_eq!(span("Ready?").style, theme.status_chip());
    assert!(span("yes").style.add_modifier.contains(Modifier::ITALIC));
    assert_eq!(span("▼").style.fg, theme.accent().fg);
    let text = out.plain_lines().join("\n");
    assert!(!text.contains('┌') && !text.contains("│ Read │"), "{text}");

    let mono = layout(&parse(md), &Theme::dark().with_mode(ColorMode::Mono), 60);
    let mono_text = mono.plain_lines().join("\n");
    assert!(
        mono_text.contains("│ Read │") && !mono_text.contains('▄'),
        "{mono_text}"
    );

    let ascii = layout(&parse(md), &Theme::dark().with_glyphs(Glyphs::ASCII), 60);
    let ascii_text = ascii.plain_lines().join("\n");
    assert!(
        ascii_text.contains("| Read |") && ascii_text.is_ascii(),
        "{ascii_text}"
    );
}

#[test]
fn a_wide_sequence_diagram_lists_its_long_labels_under_it() {
    let md = "```mermaid\nsequenceDiagram\n  A->>B: a label that is much too long to sit between two lifelines\n  B-->>A: ok\n```\n";
    let theme = Theme::dark();
    let out = layout(&parse(md), &theme, 60);
    let text = out.plain_lines().join("\n");
    assert!(text.contains("│─1─") && text.contains("┄ok┄"), "{text}");
    let legend = out
        .lines
        .iter()
        .find(|l| {
            l.spans
                .iter()
                .any(|s| s.content.contains("a label that is"))
        })
        .expect("the legend line");
    let mark = legend
        .spans
        .iter()
        .find(|s| s.content.trim() == "1")
        .expect("the number");
    assert_eq!(mark.style.fg, theme.accent().fg);
    assert!(out.plain_lines().iter().all(|l| l.width() <= 60));
}

#[test]
fn the_source_map_reaches_inside_paragraphs_and_code() {
    let text = "first words of a paragraph\nsecond source line\nthird one\n\n```\nalpha\nbeta\ngamma\n```\n\n- item\n  continued here\n";
    let out = layout(&parse(text), &Theme::dark(), 14);
    let lines = out.plain_lines();
    let line_of = |needle: &str| lines.iter().position(|l| l.contains(needle)).unwrap();
    let offset = |needle: &str| {
        let at = text.find(needle).unwrap();
        text[..at].rfind('\n').map_or(0, |i| i + 1)
    };
    for needle in ["second", "third", "beta", "gamma", "continued"] {
        assert_eq!(
            out.line_for_source(offset(needle)),
            line_of(needle),
            "{needle} in {lines:#?}"
        );
        assert_eq!(
            out.source_at(line_of(needle)),
            Some(offset(needle)),
            "{needle}"
        );
    }
    let wrapped = line_of("paragraph");
    assert!(wrapped > 0, "the first source line wraps");
    assert_eq!(out.source_at(wrapped), Some(0));
}
