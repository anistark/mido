# mido-core

The parse, layout and theme engine behind [mido](https://github.com/anistark/mido), the terminal Markdown reader. It turns Markdown into a `Document`, and a `Document` into styled lines at a width you choose.

It never touches a terminal, a file or the network. It depends on ratatui-core only for the style and text types, so you can draw the lines in a ratatui app, write them out yourself, or use the text alone.

## Install

```sh
cargo add mido-core
```

It needs Rust 1.93 or newer.

## Use

```rust
use mido_core::markdown::parse;
use mido_core::render::layout::layout;
use mido_core::render::theme::Theme;

let doc = parse("# Hello\n\nSome *styled* text and a [link](https://example.com).\n");
let page = layout(&doc, &Theme::dark(), 60);

assert_eq!(page.headings[0].text, "Hello");
assert_eq!(page.links[0].url, "https://example.com");

for line in page.plain_lines() {
    println!("{line}");
}
```

`page.lines` holds the same text as styled ratatui `Line`s, ready for a `Paragraph` in ratatui 0.30.

A fuller example prints a file with its outline and links. From a clone of the repository:

```sh
cargo run -p mido-core --example outline -- README.md
```

## What a layout holds

| Field | What it is |
| --- | --- |
| `lines` | The styled lines, already wrapped to the width |
| `headings` | Level, text, line number and GitHub-style anchor of each heading |
| `links` | Target, kind, line and columns of each link, with one entry per line for a link that wraps |
| `code` | The lines and the source of each code block, for copying |
| `images` | The rows kept free for pictures, when `Options::images` gives their sizes |
| `sources` | The byte offset in the Markdown that each line came from |

`line_for_anchor` finds the line of a heading by its anchor. `source_at` and `line_for_source` go between a line and its place in the source, which is how mido keeps the reading position when the width changes.

## Themes, color and glyphs

`Theme::builtin` takes the name of a built-in theme, and `Theme::parse` reads a [theme file](https://anistark.github.io/mido/themes/). `with_mode` picks truecolor, 256 colors or none, and `with_glyphs` swaps the symbols:

```rust
use mido_core::markdown::parse;
use mido_core::render::glyphs::Glyphs;
use mido_core::render::layout::{FrontMatterView, Options, layout_with};
use mido_core::render::theme::{ColorMode, Theme};

let theme = Theme::builtin("nord")
    .expect("nord is built in")
    .with_mode(ColorMode::Mono)
    .with_glyphs(Glyphs::ASCII);
let options = Options {
    front_matter: FrontMatterView::Hidden,
    ..Options::default()
};

let doc = parse("---\ntitle: Notes\n---\n\n- one\n- two\n");
let page = layout_with(&doc, &theme, 40, &options);

assert!(page.plain_lines().iter().all(|line| line.is_ascii()));
```

`Theme::detect_mode` reads `NO_COLOR` and `COLORTERM` to pick a mode for you.

## Untrusted documents

The lines keep any control characters that were in the Markdown. ratatui skips them when it draws. If you write the text to a terminal yourself, drop them first, or a document can send escape sequences of its own. The example shows how.

## Versions

mido-core is released together with mido, under the same version number. Before 1.0 a minor release may change the API, and the [changelog](https://github.com/anistark/mido/blob/main/CHANGELOG.md) lists those changes under `mido-core`.

## License

[MIT](https://github.com/anistark/mido/blob/main/LICENSE)
