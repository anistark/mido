//! Prints a Markdown file as plain text, then its outline and links.
//!
//! cargo run -p mido-core --example outline -- README.md

use std::error::Error;

use mido_core::markdown::parse;
use mido_core::render::layout::layout;
use mido_core::render::theme::Theme;
use mido_core::render::wrap::LinkKind;

/// Drops control characters, so the document cannot send the terminal escape sequences.
fn printable(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).collect()
}

fn main() -> Result<(), Box<dyn Error>> {
    let path = std::env::args().nth(1).ok_or("usage: outline <FILE.md>")?;
    let doc = parse(&std::fs::read_to_string(path)?);
    let page = layout(&doc, &Theme::dark(), 72);

    for line in page.plain_lines() {
        println!("{}", printable(&line));
    }

    println!("\nOutline");
    for heading in &page.headings {
        let indent = "  ".repeat(usize::from(heading.level));
        let text = printable(&heading.text);
        println!(
            "{indent}{text} (#{}, line {})",
            heading.slug,
            heading.line + 1
        );
    }

    println!("\nLinks");
    for link in page.links.iter().filter(|l| l.kind == LinkKind::Url) {
        println!("  line {}: {}", link.line + 1, printable(&link.url));
    }
    Ok(())
}
