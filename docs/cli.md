---
layout: layouts/page.njk
title: Command line
description: The mido command, its flags, stdin, and print mode for pipes.
tags: docs
order: 2
---

# Command line

```
mido [OPTIONS] [PATH]
mido docs [PAGE]
mido new <FILE>
mido completions <SHELL>
mido self update
```

`PATH` is a Markdown file, a folder, `-` for stdin, `docs` for the bundled documentation, or `themes` to list the themes. With no path, mido opens the current folder. A Markdown file that does not exist yet opens in the [editor](editing.md) and is created on the first save, unless the output goes to a pipe, where a missing file is an error, and `mido new <FILE>` does the same for any name.

## Options

| Flag | Meaning |
| --- | --- |
| `-p`, `--print` | Print styled text to stdout instead of opening the viewer |
| `-w`, `--width <COLS>` | Cap the content width in columns. The default is the full terminal width |
| `-t`, `--theme <NAME>` | Use a theme by name or a theme file by path, or `auto` to follow the terminal background |
| `--config <FILE>` | Read this config file instead of the one in the config folder |
| `--no-color` | Draw without color, the same as setting `NO_COLOR`. Structure stays through bold, italic and rules |
| `--remote-images` | Download remote images and live badge values. Images are cached in the user cache directory with a 10 MB cap |
| `--man` | Print the man page as roff to stdout |
| `-h`, `--help` | Show the help |
| `-V`, `--version` | Show the version, and say when a [newer release](#updates) is out |

## Examples

```sh
mido README.md          # open one file
mido docs/              # browse a folder: files on the left, outline on the right
mido                    # the current folder
mido -                  # read Markdown from stdin
mido -p README.md       # print styled text to stdout, pipe it to less -R
mido -w 80 notes.md     # cap the width at 80 columns
mido -t nord notes.md   # read in the Nord theme
mido themes             # list the themes with a swatch of each
mido docs               # read this documentation offline
mido docs themes        # open it on one page
mido new notes.md       # start a new file in the editor
mido completions zsh    # print zsh completions
mido self update        # install the newest release
```

## Shell completions

`mido completions <SHELL>` prints a completion script for `bash`, `zsh`, `fish`, `elvish` or `powershell` to stdout. Save it where your shell looks for completions:

```sh
mido completions bash > ~/.local/share/bash-completion/completions/mido
mido completions zsh > ~/.zfunc/_mido        # with fpath+=~/.zfunc before compinit
mido completions fish > ~/.config/fish/completions/mido.fish
```

For PowerShell, add `mido completions powershell | Out-String | Invoke-Expression` to your profile. As with `docs` and `themes`, a file or folder called `completions` in the current directory wins over the command.

## Width

By default the text runs the full width of the terminal, with small gutters on each side. `--width` caps the measure and centers the column, for anyone who prefers a fixed reading width on a wide screen.

## Themes and config

`--theme` picks one of the [built-in themes](themes.md#built-in-themes), a theme from the user themes folder, or a theme file by path, for this run only. `mido themes` lists them all with their kind and a swatch of their colors, and marks the one the config selects. As with `docs`, a file or folder called `themes` in the current directory wins over the listing.

Settings that last live in the [config file](configuration.md), and a `.mido.toml` in a project folder overrides it there. `--config` reads a different file, which is handy for trying a setup out. Flags always win over both files.

## Images

Local images render without any flag. Remote ones, `http` and `https` URLs, are skipped unless `--remote-images` is given, because opening a document should never make a network request by surprise. Downloads are capped at 10 MB and cached, so a page opens quickly the second time. See [What renders](rendering.md#images) for the terminals that draw pictures. The same flag lets [badges](rendering.md#badges) fetch their live values.

## Print mode

`-p` renders the document once and writes it to stdout with ANSI styling, so it can go through a pager or into another tool:

```sh
mido -p README.md | less -R
```

Links in print mode are OSC 8 hyperlinks, so terminals that support them make the text clickable: web links open in the browser and relative links to files that exist open as `file://` URLs. Anchors, wikilinks and footnotes stay plain text, and the plain output below has no hyperlinks.

Piping or redirecting without `-p` writes plain text with no escape codes, so this never leaks colors into a file:

```sh
mido README.md > out.txt
```

## Bundled documentation

`mido docs` opens this documentation in project mode with no network, unpacked from the binary into a temporary folder. A file or folder called `docs` in the current directory always wins, so inside a project with its own docs folder `mido docs` opens that folder, exactly like `mido docs/`.

`mido docs <PAGE>` opens one page by its file name, such as `mido docs cli` or `mido docs getting-started`, and always means the bundled copy, even next to a `docs` folder. Into a pipe it prints that page as plain text, so a script or a coding agent can read the documentation of the version it is running:

```sh
mido docs configuration | cat
```

The same pages are online as Markdown: add `.md` to a page's address, as in <https://anistark.github.io/mido/cli.md>. [llms.txt](https://anistark.github.io/mido/llms.txt) lists them for language models, and [llms-full.txt](https://anistark.github.io/mido/llms-full.txt) holds the guide in one file.

## Man page

The man page is generated at build time from the command definition. `mido --man` writes it as roff, so it can be read directly or installed:

```sh
mido --man | man -l -
mido --man > ~/.local/share/man/man1/mido.1
```

## Updates

`mido --version` asks crates.io for the newest release and adds a line under the version when one is out:

```
0.9.0 is out. Run mido self update to get it.
```

The answer is kept for a day in the user cache directory, so mido asks at most once a day, and it gives up after two seconds. It asks only when the version goes to a terminal, never into a pipe or a script, and never when a document is opened. Offline it adds nothing. Set `MIDO_NO_UPDATE_CHECK` to anything to turn the check off.

`mido self update` installs the newest release the way this mido was installed. Nothing records that at install time, so mido reads it from where the running binary sits:

| Installed with | Told apart by | Runs |
| --- | --- | --- |
| `cargo install mido` | The record cargo keeps in `.crates.toml` beside its `bin` folder | `cargo install mido` |
| `cargo install --git` | The same record, which names the repository | `cargo install --git <URL> mido`, with `--branch` when one was given |
| A Homebrew formula | A path under Homebrew's `Cellar` | `brew upgrade <FORMULA>` |

An install from crates.io asks for the newest release first and stops when it already has it. One that went to a folder other than cargo's own goes back there with `--root`. A build from a checkout, a copy from the Nix store and a binary mido cannot place are left alone, with a line saying how to update them. On Windows a program cannot be replaced while it runs, so mido prints the command for you to run.

As with `docs` and `themes`, a file or folder called `self` in the current directory wins over the command.

## Exit

`q` quits the viewer. If an overlay is open, `Esc` closes it first.
