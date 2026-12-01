//! The documentation users write, as Markdown: the docstrings of nodes and files
//! and the descriptions of parameters.

use crate::files::resolve;
use crate::search::read_source;
use serde::{Deserialize, Serialize};
use std::path::Path;

/// A text with more lines or characters than these is only shown in part, where
/// space is short.
const LONG: (usize, usize) = (18, 1200);
/// How much of such a text is shown then, at most.
const SHOWN: (usize, usize) = (12, 800);

/// Asks for the docstring of a file below the root.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct DocQuery {
    /// Relative to the root, with `/` between names.
    pub file: String,
}

/// The answer to a [`DocQuery`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileDoc {
    pub query: DocQuery,
    /// `None` if it has none, or cannot be read.
    pub doc: Option<String>,
}

/// The docstring of a Python file below `root`, read without running it.
pub fn file_doc(root: &Path, query: DocQuery) -> FileDoc {
    let doc = resolve(root, &query.file)
        .ok()
        .filter(|path| path.extension().is_some_and(|e| e == "py"))
        .and_then(|path| read_source(&path))
        .and_then(|source| module_docstring(&source));
    FileDoc { query, doc }
}

/// A docstring without the indentation of the code around it, which Markdown
/// would take for code, and without blank lines around it; `None` if nothing is
/// left. Like Python's `inspect.cleandoc`.
pub fn clean(doc: &str) -> Option<String> {
    let doc = doc.replace('\t', "        ");
    let mut lines: Vec<&str> = doc.lines().collect();
    let indent = lines
        .iter()
        .skip(1)
        .filter(|line| !line.trim().is_empty())
        .map(|line| line.len() - line.trim_start().len())
        .min()
        .unwrap_or(0);
    for (i, line) in lines.iter_mut().enumerate() {
        *line = match i {
            0 => line.trim_start(),
            _ => line.get(indent..).unwrap_or_default(),
        };
    }
    let start = lines.iter().position(|line| !line.trim().is_empty())?;
    let end = lines.iter().rposition(|line| !line.trim().is_empty())?;
    Some(lines[start..=end].join("\n"))
}

/// The docstring of a module: the string literal its source starts with, if it
/// is the whole of its first statement.
pub fn module_docstring(source: &str) -> Option<String> {
    let mut rest = source.trim_start_matches('\u{feff}');
    // Past blank lines and comments.
    loop {
        rest = rest.trim_start();
        match rest.strip_prefix('#') {
            Some(comment) => rest = comment.split_once('\n')?.1,
            None => break,
        }
    }
    let raw = rest.starts_with(['r', 'R']);
    if rest.starts_with(['r', 'R', 'u', 'U']) {
        rest = &rest[1..];
    }
    let quote = ["\"\"\"", "'''", "\"", "'"]
        .into_iter()
        .find(|quote| rest.starts_with(quote))?;
    let mut chars = rest[quote.len()..].char_indices();
    let body = &rest[quote.len()..];
    let mut text = String::new();
    while let Some((i, c)) = chars.next() {
        if body[i..].starts_with(quote) {
            let after = body[i + quote.len()..].lines().next().unwrap_or_default();
            let after = after.trim_start();
            let ends = after.is_empty() || after.starts_with(['#', ';']);
            return if ends { clean(&text) } else { None };
        }
        match c {
            '\n' if quote.len() == 1 => return None,
            '\r' => {}
            '\\' => {
                let (_, mut next) = chars.next()?;
                if next == '\r' {
                    (_, next) = chars.next()?;
                }
                match next {
                    // A line continued.
                    '\n' if !raw => {}
                    '\\' | '"' | '\'' if !raw => text.push(next),
                    'n' if !raw => text.push('\n'),
                    't' if !raw => text.push('\t'),
                    // Others are rare in documentation, and kept as written.
                    _ => {
                        text.push('\\');
                        text.push(next);
                    }
                }
            }
            c => text.push(c),
        }
    }
    None
}

/// The beginning of a long Markdown text, to show where space is short; `None` if
/// all of it can be shown. It ends between paragraphs if it can.
pub fn preview(text: &str) -> Option<&str> {
    if text.lines().count() <= LONG.0 && text.chars().count() <= LONG.1 {
        return None;
    }
    // Where the lines which fit end, and the last blank one outside code.
    let (mut end, mut paragraph, mut chars, mut offset) = (0, 0, 0, 0);
    let mut fenced = false;
    for (i, line) in text.split_inclusive('\n').enumerate() {
        chars += line.chars().count();
        if i >= SHOWN.0 || chars > SHOWN.1 {
            break;
        }
        let trimmed = line.trim();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            fenced = !fenced;
        } else if trimmed.is_empty() && !fenced {
            paragraph = offset;
        }
        offset += line.len();
        end = offset;
    }
    // Not if that would leave next to nothing.
    let mut cut = if paragraph > end / 3 { paragraph } else { end };
    if cut == 0 {
        // One very long line: between words.
        let limit = text
            .char_indices()
            .nth(SHOWN.1)
            .map_or(text.len(), |(i, _)| i);
        cut = text[..limit].rfind(' ').unwrap_or(limit);
    }
    // A heading without what it is of says nothing.
    let mut shown = text[..cut].trim_end();
    while let Some((before, last)) = shown.rsplit_once('\n')
        && last.starts_with('#')
    {
        shown = before.trim_end();
    }
    Some(shown)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn docstrings_lose_their_indentation() {
        let doc = "Title\n\n    - a\n      - b\n    ";
        assert_eq!(clean(doc).unwrap(), "Title\n\n- a\n  - b");
        assert_eq!(clean("\n    x\n    y\n").unwrap(), "x\ny");
        assert_eq!(clean("  \n "), None);
    }

    #[test]
    fn finds_module_docstrings() {
        for (source, doc) in [
            ("\"\"\"Doc.\"\"\"\nimport x\n", Some("Doc.")),
            (
                "#!/usr/bin/env python\n# c\n\n'''\nA\n\nB\n'''\n",
                Some("A\n\nB"),
            ),
            ("\u{feff}\"one line\"  # said", Some("one line")),
            ("r\"\"\"a\\nb\"\"\"", Some("a\\nb")),
            (
                "\"\"\"a \\\"\\\"\\\" \\\n b\\d\"\"\"",
                Some("a \"\"\"  b\\d"),
            ),
            ("\"\"\"Doc.\"\"\"\r\nx = 1\r\n", Some("Doc.")),
            ("import x\n\"\"\"Not one.\"\"\"", None),
            ("\"{}\".format(1)", None),
            ("f\"no\"", None),
            ("\"\"\"unfinished", None),
            ("'unfinished\n'", None),
            ("# only a comment", None),
            ("", None),
        ] {
            assert_eq!(module_docstring(source).as_deref(), doc, "{source:?}");
        }
    }

    #[test]
    fn long_texts_are_shortened_between_paragraphs() {
        assert_eq!(preview("short\n\ntext"), None);
        let paragraph = "line\n".repeat(5);
        let long = [paragraph.as_str(); 6].join("\n");
        assert_eq!(
            preview(&long).unwrap(),
            format!("{paragraph}\n{}", paragraph.trim_end())
        );
        let headed = format!("{paragraph}\n## Next\n\n{}", "x\n".repeat(30));
        assert_eq!(preview(&headed).unwrap(), paragraph.trim_end());
        // Not within code, unless there is nothing else.
        let code = format!("Intro.\n\nMore.\n\n```\n{}```", "a\n\n".repeat(20));
        assert_eq!(preview(&code).unwrap(), "Intro.\n\nMore.");
        let words = "word ".repeat(400);
        let shown = preview(&words).unwrap();
        assert!(shown.ends_with("word") && shown.len() <= SHOWN.1);
        assert!(preview(&"é".repeat(2000)).unwrap().chars().count() <= SHOWN.1);
    }

    #[test]
    fn only_reads_python_files_below_the_root() {
        let top = std::env::temp_dir().join(format!("plexure-doc-{}", std::process::id()));
        let root = top.join("root");
        std::fs::create_dir_all(&root).unwrap();
        for file in ["root/a.py", "root/a.txt", "b.py"] {
            std::fs::write(top.join(file), "\"Doc\"").unwrap();
        }
        let doc = |file: &str| file_doc(&root, DocQuery { file: file.into() }).doc;
        assert_eq!(doc("a.py").as_deref(), Some("Doc"));
        for refused in ["a.txt", "../b.py", "missing.py"] {
            assert_eq!(doc(refused), None, "{refused}");
        }
        std::fs::remove_dir_all(top).unwrap();
    }
}
