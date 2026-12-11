use std::collections::HashSet;

use ratatui_core::style::Style;
use ratatui_core::text::Span;

use crate::render::glyphs::Glyphs;
use crate::render::layout::Heading;

/// How the route from the top of the tree to the active row meets a row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Route {
    #[default]
    Off,
    /// The route runs down through this row at the given depth, on its way to a later row.
    Through(usize),
    /// The active row, or one of its ancestors.
    Stop,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub index: usize,
    pub prefix: String,
    pub marker: &'static str,
    pub has_children: bool,
    pub collapsed: bool,
    pub route: Route,
    /// The route goes on from this row into its children.
    pub leads: bool,
}

/// A row's prefix as spans, two columns a level: the connector the route
/// runs along in `lit` and the others in `quiet`.
pub fn guides(prefix: &str, route: Route, quiet: Style, lit: Style) -> Vec<Span<'static>> {
    let chars: Vec<char> = prefix.chars().collect();
    let cells = chars.chunks(2).count();
    chars
        .chunks(2)
        .enumerate()
        .flat_map(|(i, cell)| {
            let last = i + 1 == cells;
            let (head, tail) = match route {
                Route::Stop if last => (lit, lit),
                Route::Through(depth) if depth == i + 1 => (lit, if last { quiet } else { lit }),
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

#[derive(Debug, Default, Clone)]
pub struct Tree {
    depths: Vec<usize>,
    parents: Vec<Option<usize>>,
}

impl Tree {
    pub fn new(headings: &[Heading]) -> Self {
        let mut stack: Vec<u8> = Vec::new();
        let depths = headings
            .iter()
            .map(|h| {
                while stack.last().is_some_and(|&level| level >= h.level) {
                    stack.pop();
                }
                stack.push(h.level);
                stack.len() - 1
            })
            .collect();
        Self::from_depths(depths)
    }

    pub fn from_depths(depths: Vec<usize>) -> Self {
        let mut stack: Vec<usize> = Vec::new();
        let mut parents = Vec::with_capacity(depths.len());
        for (i, &depth) in depths.iter().enumerate() {
            stack.truncate(depth);
            parents.push(stack.last().copied());
            stack.push(i);
        }
        Self { depths, parents }
    }

    pub fn len(&self) -> usize {
        self.depths.len()
    }

    pub fn is_empty(&self) -> bool {
        self.depths.is_empty()
    }

    pub fn parent(&self, i: usize) -> Option<usize> {
        self.parents.get(i).copied().flatten()
    }

    pub fn has_children(&self, i: usize) -> bool {
        self.parents.get(i + 1) == Some(&Some(i))
    }

    pub fn visible_ancestor(&self, i: usize, collapsed: &HashSet<usize>) -> usize {
        let mut shown = i;
        let mut cursor = self.parent(i);
        while let Some(p) = cursor {
            if collapsed.contains(&p) {
                shown = p;
            }
            cursor = self.parent(p);
        }
        shown
    }

    fn routes(&self, active: Option<usize>) -> Vec<Route> {
        let mut routes = vec![Route::Off; self.len()];
        let mut cursor = active.filter(|&a| a < self.len());
        while let Some(stop) = cursor {
            routes[stop] = Route::Stop;
            cursor = self.parent(stop);
            if let Some(parent) = cursor {
                for route in &mut routes[parent + 1..stop] {
                    *route = Route::Through(self.depths[stop]);
                }
            }
        }
        routes
    }

    pub fn rows(
        &self,
        collapsed: &HashSet<usize>,
        glyphs: &Glyphs,
        active: Option<usize>,
    ) -> Vec<Row> {
        let routes = self.routes(active);
        (0..self.len())
            .filter(|&i| self.visible_ancestor(i, collapsed) == i)
            .map(|i| {
                let depth = self.depths[i];
                let mut prefix = String::new();
                for level in 1..depth {
                    let ancestor = (0..i).rev().find(|&j| self.depths[j] == level);
                    let open = ancestor.is_some_and(|a| self.has_later_sibling(a));
                    prefix.push_str(if open { glyphs.pipe } else { "  " });
                }
                if depth > 0 {
                    prefix.push_str(if self.has_later_sibling(i) {
                        glyphs.branch
                    } else {
                        glyphs.last
                    });
                }
                let has_children = self.has_children(i);
                let is_collapsed = has_children && collapsed.contains(&i);
                let marker = match (has_children, is_collapsed) {
                    (false, _) => "  ",
                    (true, false) => glyphs.expanded,
                    (true, true) => glyphs.collapsed,
                };
                Row {
                    index: i,
                    prefix,
                    marker,
                    has_children,
                    collapsed: is_collapsed,
                    route: routes[i],
                    leads: routes[i] == Route::Stop
                        && active != Some(i)
                        && has_children
                        && !is_collapsed,
                }
            })
            .collect()
    }

    fn has_later_sibling(&self, i: usize) -> bool {
        self.depths[i + 1..]
            .iter()
            .find(|&&d| d <= self.depths[i])
            .is_some_and(|&d| d == self.depths[i])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn heading(level: u8, text: &str) -> Heading {
        Heading {
            level,
            text: text.to_string(),
            line: 0,
            slug: String::new(),
        }
    }

    fn render(headings: &[Heading], collapsed: &HashSet<usize>) -> Vec<String> {
        Tree::new(headings)
            .rows(collapsed, &Glyphs::UNICODE, None)
            .iter()
            .map(|r| format!("{}{}{}", r.prefix, r.marker, headings[r.index].text))
            .collect()
    }

    fn sample() -> Vec<Heading> {
        vec![
            heading(1, "Title"),
            heading(2, "A"),
            heading(3, "A1"),
            heading(3, "A2"),
            heading(2, "B"),
            heading(3, "B1"),
        ]
    }

    #[test]
    fn nested_tree_with_connectors_and_markers() {
        assert_eq!(
            render(&sample(), &HashSet::new()),
            [
                "▾ Title",
                "├─▾ A",
                "│ ├─  A1",
                "│ ╰─  A2",
                "╰─▾ B",
                "  ╰─  B1"
            ]
        );
    }

    #[test]
    fn collapsed_nodes_hide_descendants() {
        let collapsed = HashSet::from([1]);
        assert_eq!(
            render(&sample(), &collapsed),
            ["▾ Title", "├─▸ A", "╰─▾ B", "  ╰─  B1"]
        );
        let tree = Tree::new(&sample());
        assert_eq!(tree.visible_ancestor(2, &collapsed), 1);
        assert_eq!(tree.visible_ancestor(5, &collapsed), 5);
        assert_eq!(render(&sample(), &HashSet::from([0])), ["▸ Title"]);
    }

    #[test]
    fn route_runs_from_the_root_to_the_active_row() {
        let route = |active| -> Vec<Route> {
            Tree::new(&sample())
                .rows(&HashSet::new(), &Glyphs::UNICODE, Some(active))
                .iter()
                .map(|r| r.route)
                .collect()
        };
        use Route::{Off, Stop, Through};
        assert_eq!(route(3), [Stop, Stop, Through(2), Stop, Off, Off]);
        assert_eq!(
            route(5),
            [Stop, Through(1), Through(1), Through(1), Stop, Stop]
        );
        let rows = Tree::new(&sample()).rows(&HashSet::from([1]), &Glyphs::UNICODE, Some(3));
        assert_eq!(rows[1].route, Stop);
        assert!(rows[0].leads && !rows[1].leads);
    }

    #[test]
    fn skipped_levels_and_multiple_roots() {
        let h = [
            heading(2, "Intro"),
            heading(4, "Deep"),
            heading(2, "Next"),
            heading(1, "Root"),
        ];
        assert_eq!(
            render(&h, &HashSet::new()),
            ["▾ Intro", "╰─  Deep", "  Next", "  Root"]
        );
        let tree = Tree::new(&h);
        assert_eq!(tree.parent(1), Some(0));
        assert!(!tree.has_children(3));
    }
}
