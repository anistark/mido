//! Directory trees pasted into a code block, read back into nodes so the layout can draw
//! them the way the panels draw theirs.

use super::wrap::width;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Node {
    pub depth: usize,
    pub name: String,
    /// Whatever follows the name after a gap, usually a `# comment`.
    pub note: Option<String>,
    /// The line of the block the node came from.
    pub line: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FileTree {
    pub nodes: Vec<Node>,
    /// The source starts on a branch, so its nodes hang from a root that is not written.
    pub rootless: bool,
    /// The count `tree` prints last, with its line.
    pub summary: Option<(usize, String)>,
}

struct Split<'a> {
    column: usize,
    branch: bool,
    rest: &'a str,
}

fn is_dash(c: char) -> bool {
    matches!(c, '─' | '━' | '╌' | '-')
}

/// Takes the connectors off the front of a line.
fn split(line: &str) -> Split<'_> {
    let mut chars = line.char_indices().peekable();
    let mut branch = false;
    let mut at = line.len();
    while let Some(&(i, c)) = chars.peek() {
        let next = line[i + c.len_utf8()..].chars().next();
        let elbow = match c {
            '├' | '└' | '╰' | '┣' | '┗' => true,
            '|' | '+' | '`' | '\\' => next == Some('-'),
            _ => false,
        };
        if elbow {
            chars.next();
            while chars.next_if(|&(_, d)| is_dash(d)).is_some() {}
            while chars.next_if(|&(_, d)| d == ' ').is_some() {}
            branch = true;
            at = chars.peek().map_or(line.len(), |&(j, _)| j);
            break;
        }
        if !matches!(c, ' ' | '\u{a0}' | '\t' | '│' | '┃' | '|') {
            at = i;
            break;
        }
        chars.next();
    }
    Split {
        column: width(&line[..at]),
        branch,
        rest: line[at..].trim_end(),
    }
}

fn name_and_note(rest: &str) -> (String, Option<String>) {
    let gap = [rest.find("  "), rest.find(" # ")]
        .into_iter()
        .flatten()
        .min();
    match gap {
        Some(i) => {
            let note = rest[i..].trim();
            (
                rest[..i].to_string(),
                (!note.is_empty()).then(|| note.to_string()),
            )
        }
        None => (rest.to_string(), None),
    }
}

fn is_summary(line: &str) -> bool {
    line.starts_with(|c: char| c.is_ascii_digit())
        && (line.contains("director") || line.contains("file"))
}

/// Reads `source` as a directory tree. `None` when any line is something else, so a block
/// that only looks like a tree in places stays code.
pub fn parse(source: &str) -> Option<FileTree> {
    let mut lines: Vec<(usize, &str)> = source
        .lines()
        .enumerate()
        .filter(|(_, l)| !l.trim().is_empty())
        .collect();
    let summary = lines
        .pop_if(|(_, l)| is_summary(l))
        .map(|(i, l)| (i, l.trim().to_string()));
    let mut nodes = Vec::new();
    let mut columns: Vec<usize> = Vec::new();
    let mut branches = 0;
    let mut rootless = false;
    for (line, text) in lines {
        let part = split(text);
        if part.rest.is_empty() {
            if part.branch {
                return None;
            }
            continue;
        }
        if !part.branch && part.column > 0 {
            return None;
        }
        if nodes.is_empty() {
            rootless = part.branch;
        }
        branches += usize::from(part.branch);
        while columns.last().is_some_and(|&c| c >= part.column) {
            columns.pop();
        }
        let (name, note) = name_and_note(part.rest);
        nodes.push(Node {
            depth: columns.len(),
            name,
            note,
            line,
        });
        columns.push(part.column);
    }
    if branches == 0 || nodes.len() < 2 || nodes.len() - branches > branches {
        return None;
    }
    Some(FileTree {
        nodes,
        rootless,
        summary,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shape(source: &str) -> Vec<(usize, String)> {
        parse(source)
            .unwrap()
            .nodes
            .into_iter()
            .map(|n| (n.depth, n.name))
            .collect()
    }

    fn pairs(nodes: &[(usize, &str)]) -> Vec<(usize, String)> {
        nodes.iter().map(|&(d, n)| (d, n.to_string())).collect()
    }

    #[test]
    fn box_drawing_tree_with_a_root_and_notes() {
        let source = "app/\n├── src/\n│   ├── main.rs   # entry\n│   └── lib.rs\n└── README.md\n\n2 directories, 3 files\n";
        let tree = parse(source).unwrap();
        assert!(!tree.rootless);
        assert_eq!(
            shape(source),
            pairs(&[
                (0, "app/"),
                (1, "src/"),
                (2, "main.rs"),
                (2, "lib.rs"),
                (1, "README.md")
            ])
        );
        assert_eq!(tree.nodes[2].note.as_deref(), Some("# entry"));
        assert_eq!(tree.nodes[2].line, 2);
        assert_eq!(
            tree.summary,
            Some((6, "2 directories, 3 files".to_string()))
        );
    }

    #[test]
    fn ascii_trees_and_trees_without_a_root() {
        let ascii = "pkg\n|-- a.md\n|   `-- b.md\n+-- c\n\\-- d # last\n";
        assert_eq!(
            shape(ascii),
            pairs(&[(0, "pkg"), (1, "a.md"), (2, "b.md"), (1, "c"), (1, "d")])
        );
        let rootless = parse("├─ a\n│  ╰─ b\n╰─ c\n").unwrap();
        assert!(rootless.rootless);
        assert_eq!(
            rootless.nodes.iter().map(|n| n.depth).collect::<Vec<_>>(),
            [0, 1, 0]
        );
    }

    #[test]
    fn anything_else_stays_code() {
        for source in [
            "fn main() {\n    println!(\"hi\");\n}\n",
            "| a | b |\n| - | - |\n",
            "total 3\nalpha\nbeta\n",
            "src/\n  main.rs\n",
            "one\ntwo\nthree\n└── four\n",
            "├── \n└── a\n",
            "+page.svelte\n-flag\n",
        ] {
            assert_eq!(parse(source), None, "{source}");
        }
    }
}
