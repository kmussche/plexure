//! The documentation tab: [`GUIDE`], shown with just as much Markdown as it uses:
//! headings, paragraphs, lists, `code` and fenced blocks of code.

use egui::text::LayoutJob;
use egui::{FontSelection, Frame, Label, RichText, TextFormat, TextStyle, Ui};
use std::sync::LazyLock;

/// The user documentation, which the Python package also ships as a file.
pub const GUIDE: &str = include_str!("../../../python/plexure/guide.md");

#[derive(Debug, PartialEq)]
enum Block<'a> {
    /// The number of `#`, and the text.
    Heading(usize, &'a str),
    Paragraph(String),
    Item(String),
    Code(String),
}

fn parse(markdown: &str) -> Vec<Block<'_>> {
    let mut blocks = Vec::new();
    let mut lines = markdown.lines();
    // Whether the next line continues the last block.
    let mut open = false;
    while let Some(line) = lines.next() {
        if line.starts_with("```") {
            let code: Vec<&str> = lines.by_ref().take_while(|l| *l != "```").collect();
            blocks.push(Block::Code(code.join("\n")));
            open = false;
        } else if line.starts_with('#') {
            let text = line.trim_start_matches('#');
            blocks.push(Block::Heading(line.len() - text.len(), text.trim()));
            open = false;
        } else if line.trim().is_empty() {
            open = false;
        } else if let Some(item) = line.strip_prefix("- ") {
            blocks.push(Block::Item(item.to_owned()));
            open = true;
        } else if open && let Some(Block::Paragraph(text) | Block::Item(text)) = blocks.last_mut() {
            text.push(' ');
            text.push_str(line.trim());
        } else {
            blocks.push(Block::Paragraph(line.to_owned()));
            open = true;
        }
    }
    blocks
}

/// [`GUIDE`] as blocks, parsed once rather than for every frame.
static BLOCKS: LazyLock<Vec<Block<'static>>> = LazyLock::new(|| parse(GUIDE));

/// `text` with what is between backticks set as code.
fn inline(ui: &Ui, text: &str) -> LayoutJob {
    let style = ui.style();
    let plain = TextFormat {
        font_id: FontSelection::Default.resolve(style),
        color: style.visuals.text_color(),
        ..TextFormat::default()
    };
    let code = TextFormat {
        font_id: TextStyle::Monospace.resolve(style),
        color: style.visuals.strong_text_color(),
        background: style.visuals.code_bg_color,
        ..TextFormat::default()
    };
    let mut job = LayoutJob::default();
    for (i, part) in text.split('`').enumerate() {
        let format = if i % 2 == 0 { &plain } else { &code };
        job.append(part, 0.0, format.clone());
    }
    job
}

fn code(ui: &mut Ui, text: &str) {
    Frame::group(ui.style())
        .fill(ui.visuals().extreme_bg_color)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            if ui.small_button("Copy").clicked() {
                ui.ctx().copy_text(text.to_owned());
            }
            // Long lines scroll rather than wrap, as indentation matters.
            egui::ScrollArea::horizontal()
                .id_salt(text)
                .show(ui, |ui| {
                    ui.add(Label::new(RichText::new(text).monospace()).extend());
                });
        });
}

pub(crate) fn show(ui: &mut Ui) {
    for block in BLOCKS.iter() {
        match *block {
            Block::Heading(level, text) => {
                ui.add_space(8.0);
                let size = match level {
                    1 => 22.0,
                    2 => 18.0,
                    _ => 15.0,
                };
                ui.label(RichText::new(text).strong().size(size));
            }
            Block::Paragraph(ref text) => {
                ui.add_space(4.0);
                let job = inline(ui, text);
                ui.add(Label::new(job).wrap());
            }
            Block::Item(ref text) => {
                ui.horizontal_top(|ui| {
                    ui.label("•");
                    let job = inline(ui, text);
                    ui.add(Label::new(job).wrap());
                });
            }
            Block::Code(ref text) => {
                ui.add_space(4.0);
                code(ui, text);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_markdown_the_guide_uses() {
        let markdown = "# Title\n\nOne\ntwo `x`.\n\n- a\n  b\n- c\n```python\nif x:\n\n    y\n```\nAfter\n### Sub";
        assert_eq!(
            parse(markdown),
            [
                Block::Heading(1, "Title"),
                Block::Paragraph("One two `x`.".into()),
                Block::Item("a b".into()),
                Block::Item("c".into()),
                Block::Code("if x:\n\n    y".into()),
                Block::Paragraph("After".into()),
                Block::Heading(3, "Sub"),
            ]
        );
    }

    #[test]
    fn the_guide_covers_every_decorator() {
        for decorator in ["### @node()", "### @bind(", "### @image("] {
            assert!(GUIDE.contains(decorator), "{decorator}");
        }
    }
}
