---
layout: layouts/page.njk
title: What renders
description: Every Markdown element mido draws, how it looks, and how Mermaid diagrams become text.
tags: docs
order: 7
---

# What renders

mido parses CommonMark plus the GitHub extensions and draws every element with its own treatment. Anything it cannot render is shown as source rather than dropped.

## Headings

| Level | Treatment |
| --- | --- |
| H1 | A title chip: bold dark text on the accent color |
| H2 | Bold in the second accent, underlined by a rule exactly as wide as the text |
| H3 | Bold in the third accent, with a faint `###` marker and a hanging indent |
| H4 to H6 | Faint `#` markers. H6 is italic |

## Text

- Paragraphs wrap at the measure, with one blank line between blocks.
- *Emphasis*, **strong** and ~~strikethrough~~ use the terminal's italic, bold and crossed-out attributes, and fall back to color where an attribute is missing.
- `Inline code` sits on a tinted background with a space of padding each side.
- Link text is a pill: it sits on a tinted band with a half-block cap at each end, as in `▐docs▌`. A link that leaves mido for a web address or another app closes with `↗`, as in `▐docs↗▌`, and a link to a file, a heading or a wiki page does not. A link that wraps keeps its caps on its first and last word. The URL is shown dim after the pill, except in a [table](#tables) too wide for the screen. Wikilinks like `[[Page]]` are pills without a URL. The selected link takes the accent color. Without color there is no band, so the text is underlined and keeps the `↗`. In print mode links are OSC 8 hyperlinks as well.
- Emoji shortcodes such as `:tada:` become the emoji, using GitHub's shortcode table.
- Math in `$..$` is shown as styled source, delimiters included, so nothing is guessed.
- Footnote markers are superscript digits, and the definitions collect after a rule at the end of the document. Select a marker with `]` and press `Enter` to read the note in a popup.
- Smart punctuation turns straight quotes and dashes into their typographic forms.

## Lists

Nested lists use `•`, `◦` and `▪` by depth, with the markers colored by depth. Ordered lists keep the numbers from the source. Task lists draw `○` for an open task and `✓` for a done one, with done items muted.

## Blockquotes and alerts

A bar in the quote color runs down the left with the text in italic. Nested quotes add a bar per level.

GitHub alerts are blockquotes that start with `[!NOTE]`, `[!TIP]`, `[!IMPORTANT]`, `[!WARNING]` or `[!CAUTION]`. Each kind gets its own color for the bar, an icon and a label on the first line, and the body stays upright:

```markdown
> [!WARNING]
> Ctrl-c leaves the viewer without asking.
```

## Definition lists

A term on its own line followed by lines starting with `: ` renders the term in bold and each definition indented beneath it.

## Containers

The `:::` blocks that Docusaurus and VitePress write are drawn as [alerts](#blockquotes-and-alerts):

```markdown
:::tip[Read this first]
Any Markdown goes here.
:::
```

| Kind | Drawn as |
| --- | --- |
| `note`, `info`, `details` | A note, labelled Note, Info or Details |
| `tip` | A tip |
| `important` | Important |
| `warning` | A warning |
| `caution`, `danger` | Caution, labelled Caution or Danger |

A title, as `:::tip[Title]` or `::: tip Title`, takes the place of the label, and attributes in braces after it are left out. `details` is always open. Containers nest, inside each other and in lists and quotes, with more colons on the outer one or the same number.

Any other kind, such as `:::columns` or Pandoc's `::: {.note}`, and a container that is never closed, is shown as source: its `:::` lines stay as written, each on its own line, and the Markdown between them renders as usual.

## Images

An image on its own line is drawn in the terminal. mido queries the terminal for a graphics protocol at startup and uses Kitty, iTerm2 or Sixel when one answers, falling back to half-block characters everywhere else, including over SSH and inside tmux. The picture is scaled to the measure, at most 40 rows tall, and the alt text becomes a caption under it. `i` hides and shows images, and the notice names the protocol in use.

Local files resolve relative to the document. Remote images are off by default. Start mido with `--remote-images` to fetch them, capped at 10 MB each and cached in the user cache directory.

Images inside a sentence, images that fail to load and every image in print mode show as a placeholder with the alt text and path.

Terminals checked so far, with the protocol mido picked:

| Terminal | Protocol | Notes |
| --- | --- | --- |
| Ghostty 1.3 on macOS | Kitty | The real picture |
| Apple Terminal 2.15 on macOS | Half blocks | No graphics protocol, so the picture is drawn in colored blocks |

Kitty, iTerm2, WezTerm, Alacritty, Windows Terminal, VS Code's terminal, tmux and SSH have not been checked yet. To check one, open a file with a picture and press `i` twice: the notice says which protocol mido found.

## Badges

Badge images, the shields.io row that READMEs open with, are drawn as labels instead of image placeholders: a two-tone chip with the badge name on the left and its value on the right, linked wherever the badge links, so `]` and `Enter` follow it. The value side takes the badge's own color, read from the URL of a static badge or from the SVG of a fetched one, with dark or light text picked for contrast. The name side stays on the theme unless the URL sets `labelColor`. mido recognises the shields.io, badgen, badge.fury.io, forthebadge and deps.rs hosts, plus any URL with a `badge` segment such as GitHub's `badge.svg`. A static shields badge carries its text in the URL, so it shows in full offline. A live badge such as a crate version only knows its name until mido fetches it: start with `--remote-images` and the value is read from the badge's SVG title, so `crates.io` becomes `crates.io v0.4.0`. Nothing is downloaded without that flag.

## Display math

A `$$` block on its own renders as a fenced block of styled source:

```markdown
$$
\int_0^1 x^2 \, dx = \frac{1}{3}
$$
```

## Code

Fenced and indented code blocks sit on a tinted background behind a left bar, with the language label in the top right corner. Syntax highlighting covers the languages bat ships, through syntect and two-face, and loads lazily so opening a file stays instant. Code is never wrapped: a line wider than the screen is clipped with a faint `…` at the edge.

## Directory trees

A directory tree pasted into a code block is drawn the way the [files sidebar](panels.md) draws its tree, with a `tree` label. This source:

````markdown
```
app/
├── src/
│   ├── main.rs      # the entry point
│   └── render/
└── README.md
```
````

becomes:

```
app/
├── src/
│   ├── main.rs      # the entry point
│   └── render/
└── README.md
```

A folder gets a fold marker, `▾` when the tree lists what is inside and `▸` when it does not, and a file gets a `○` station. A name that ends in `/` is a folder, and so is anything with entries under it. Whatever follows a name after two spaces, usually a `# comment`, is kept as a faint note, and the notes line up in one column. The count that `tree` prints last stays as a faint line at the bottom.

A folder with entries under it folds. `]` and `[` stop at each one as they do at links, `Enter` or a click folds it shut or opens it again, and the connectors from the top of the tree down to the selected folder take the accent color, as the sidebar's do for the open file. Folds last until the file changes, and print mode shows every tree open.

The block has to have no language, or `text`, `txt`, `plain`, `plaintext` or `tree`. Trees drawn with box characters (`├──`, `└──`) and with ASCII (`|--`, `+--`, `` `-- ``, `\--`) are both read, with or without a line for the root, and under `glyphs = "ascii"` they are all drawn in ASCII. If any line is not part of a tree, the block stays ordinary code. Copying the block with `y` gives the source as it was written.

## Tables

GFM tables are drawn with light box characters, a bold header row on a surface band and a heavy line under it, and a blank row between body rows. Column alignment from the source is honoured, and long cells wrap inside their column instead of pushing the table wider than the screen. When a table does not fit, short columns of 20 cells or less stay on one line and the longer columns share what is left in proportion to their content, so a column of prose gets most of the room. That holds while the longer columns are left about 20 cells each. On a narrower screen the short columns wrap too, and when even the longest words do not fit, the widest column gives up room first. A table that does not fit also shows its links without the URL after them, so a column of links is as wide as its link text and the room goes to the columns you read. The links still work: `]` and `Enter` follow them, the status bar shows where the selected one goes, and print mode keeps them as OSC 8 hyperlinks. A link written as a bare URL keeps its text. A word longer than 20 cells, such as that bare URL or a long path, breaks where its column ends instead of holding the column open, and counts for half its length in the share.

## Rules and raw HTML

A thematic break is a `─` rule across the measure. Raw HTML is shown as-is, faint, wrapped like text.

## Mermaid diagrams

A fenced block with the `mermaid` language is drawn as a text diagram in the code style, with a `mermaid` label. This source:

````markdown
```mermaid
graph TD
  A[Start] --> B{Ready?}
  B -->|yes| C(Go)
  B -->|no| D[Wait]
  D --> B
  C --> E((Done))
```
````

becomes this in the terminal:

```
       ▄▄▄▄▄▄▄▄▄
         Start
       ▀▀▀▀▀▀▀▀▀
           │
           ▼
      ▄▄▄▄▄▄▄▄▄▄
        Ready?  ◄───────┐
      ▀▀▀▀▀▀▀▀▀▀        │
    ┌──┘  └─────┐       │
    │           │       │
   yes         no       │
    │           │       │
    ▼           ▼       │
 ▄▄▄▄▄▄        ▄▄▄▄▄▄▄▄ │
   Go            Wait  ─┘
 ▀▀▀▀▀▀        ▀▀▀▀▀▀▀▀
    │
    ▼
▄▄▄▄▄▄▄▄
  Done
▀▀▀▀▀▀▀▀
```

Each box is a tile: a solid block in the theme's `node_bg` with a half-block edge above and below it, and its label in bold. A decision such as `Ready?` is a tile in the accent color. Connectors are faint with arrowheads in the accent color, and the text on a connector is italic. A connector that runs straight for several rows is drawn as one row, so a diagram stays short.

A class keeps the rules between its name, its fields and its methods as thin lines inside its tile. The frame of a subgraph stays a line around the tiles in it. A sequence diagram draws its participants and its notes as tiles.

A tile is made of color. Without color, and with `glyphs = "ascii"`, boxes keep the outlines the diagram crates draw.

Flowcharts, sequence, class and state diagrams go through mmdflux, and those are the types that get tiles. Pie, gantt, mindmap, timeline, git graphs and a dozen other types go through mermaid-text and are shown as it draws them.

A diagram wider than the measure is made to fit. A flowchart, class or state diagram first draws with closer gaps, and if that is not enough it turns: one written left to right is drawn top down, and one written top down is drawn left to right. A sequence diagram spaces its lifelines by its longest label, so the labels too long for the measure move under the diagram, numbered, and leave the number on the arrow:

```
▄▄▄▄▄▄▄▄           ▄▄▄▄▄▄▄▄▄▄          ▄▄▄▄▄▄▄▄▄▄
  User               Viewer              Layout
▀▀▀▀▀▀▀▀           ▀▀▀▀▀▀▀▀▀▀          ▀▀▀▀▀▀▀▀▀▀
    │                   │                   │
    │─1────────────────>│                   │
    │                   │                   │
    │                   │─2────────────────>│
    │                   │                   │
    │                   │<┄lines and links┄┄│
    │                   │                   │
    │<┄redraw┄┄┄┄┄┄┄┄┄┄┄│                   │
    │                   │                   │

 1  press Enter on a folder in the directory tree
 2  lay out again with the fold and keep the selected link
```

A diagram that numbers its own messages with `autonumber` keeps those numbers in the list. A diagram of a type neither crate handles, or one that fits no way, keeps its labelled source instead.

## Front matter

A YAML (`---`) or TOML (`+++`) block at the top of a file is kept out of the text and shown as a row of labels, one two-tone chip per field with the key on the left and the value on the right. Lists read as comma-separated values, nested tables become dotted keys such as `author.name`, and long values are clipped at 40 columns. `m` swaps the row for a highlighted card with the source and back again. The pages of this documentation carry front matter for the site generator, so they are an example.

## What GitHub renders, and what mido does

| Element | mido |
| --- | --- |
| Headings, paragraphs, emphasis, strong, strikethrough | Rendered |
| Inline code, fenced and indented code, syntax highlighting | Rendered |
| Links, autolinks, reference links | Rendered as pills, URL shown dim |
| Wikilinks | Rendered, resolved in the folder |
| Images | Rendered in Kitty, iTerm2, Sixel and half-block terminals, placeholder in print mode |
| Badges | Rendered as labels, live values with `--remote-images` |
| Lists, ordered lists, task lists | Rendered |
| Definition lists | Rendered |
| Blockquotes | Rendered |
| Alerts | Rendered with bar, icon and label |
| Tables with alignment | Rendered |
| Footnotes | Rendered, with a popup for the note |
| Emoji shortcodes | Rendered |
| Mermaid diagrams | Rendered as text for the supported types, source with a label otherwise |
| Directory trees in a code block | Rendered like the files sidebar and foldable, GitHub shows them as code |
| Math | Fallback, shown as styled source |
| Front matter | Rendered as labels, `m` opens the card |
| Raw HTML | Fallback, shown as faint source |
| `:::` containers | Rendered as alerts for the known kinds, source otherwise. GitHub shows them as text |
| Thematic breaks | Rendered |
