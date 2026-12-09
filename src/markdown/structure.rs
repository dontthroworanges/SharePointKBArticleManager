//! What a reader's assistive technology finds in Markdown source: its headings, pictures,
//! links and tables, each at its place in the source, for the accessibility check (see
//! `crate::accessibility`). The page itself sends the same from the visual editor.

use super::parse::{is_media_line, options, parse_media};
use comrak::nodes::NodeValue;
use comrak::{Arena, Node, parse_document};

/// A part of the page that the check looks at.
#[derive(Clone, Debug, PartialEq)]
pub enum Part {
    Heading {
        level: u8,
        text: String,
    },
    /// A picture or video, with its alt text. `attributes` are those of a `:::image:::` in the
    /// visual editor, which can be edited in the picture dialog.
    Picture {
        alt: String,
        source: String,
        attributes: Option<Vec<(String, String)>>,
    },
    Link {
        text: String,
        href: String,
    },
    /// A table, with the text of each cell of its header row.
    Table {
        header: Vec<String>,
    },
}

/// A part, from and to positions in the page (here, UTF-16 offsets in the source).
#[derive(Clone, Debug, PartialEq)]
pub struct Placed {
    pub part: Part,
    pub from: usize,
    pub to: usize,
}

/// The parts of Markdown `source`, in order.
pub fn structure(source: &str) -> Vec<Placed> {
    let arena = Arena::new();
    let root = parse_document(&arena, source, &options());
    let lines = Lines::new(source);
    let mut parts = Vec::new();
    for node in root.descendants() {
        let data = node.data();
        let (start, end) = (data.sourcepos.start, data.sourcepos.end);
        let range = || lines.range(start.line, start.column, end.line, end.column);
        let part = match &data.value {
            NodeValue::Heading(heading) => Part::Heading {
                level: heading.level,
                text: text_of(node),
            },
            // A `:::image:::` is a paragraph of its own to the parser.
            NodeValue::Paragraph => {
                for line in start.line..=end.line {
                    let text = lines.line(line);
                    if !is_media_line(text) {
                        continue;
                    }
                    if let Some(media) = parse_media(text) {
                        let (from, to) = lines.range(line, 1, line, text.trim_end().len());
                        let part = Part::Picture {
                            alt: media.alt_text().trim().to_string(),
                            source: media.source().to_string(),
                            attributes: None,
                        };
                        parts.push(Placed { part, from, to });
                    }
                }
                continue;
            }
            NodeValue::Image(image) => Part::Picture {
                alt: text_of(node),
                source: image.url.clone(),
                attributes: None,
            },
            NodeValue::Link(link) => Part::Link {
                text: text_of(node),
                href: link.url.clone(),
            },
            NodeValue::WikiLink(link) => Part::Link {
                text: text_of(node),
                href: link.url.clone(),
            },
            NodeValue::Table(_) => {
                let header = node
                    .first_child()
                    .filter(|row| matches!(&row.data().value, NodeValue::TableRow(row) if row.header))
                    .map(|row| row.children().map(text_of).collect())
                    .unwrap_or_default();
                Part::Table { header }
            }
            _ => continue,
        };
        let (from, to) = range();
        parts.push(Placed { part, from, to });
    }
    parts
}

/// The text a reader sees in a node, with a picture's alt text for the picture.
fn text_of<'a>(node: Node<'a>) -> String {
    let mut text = String::new();
    for part in node.descendants().skip(1) {
        match &part.data().value {
            NodeValue::Text(literal) => text.push_str(literal),
            NodeValue::Code(code) => text.push_str(&code.literal),
            NodeValue::SoftBreak | NodeValue::LineBreak => text.push(' '),
            _ => {}
        }
    }
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Where each line of the source starts, to turn the parser's lines and columns into offsets.
struct Lines<'s> {
    text: &'s str,
    /// Byte offsets.
    starts: Vec<usize>,
}

impl<'s> Lines<'s> {
    fn new(text: &'s str) -> Self {
        let mut starts = vec![0];
        starts.extend(text.match_indices('\n').map(|(at, _)| at + 1));
        Self { text, starts }
    }

    /// Line `number`, counted from 1, without its line break.
    fn line(&self, number: usize) -> &'s str {
        let start = self.starts.get(number.wrapping_sub(1)).copied().unwrap_or(self.text.len());
        let end = self.starts.get(number).map_or(self.text.len(), |next| next - 1);
        self.text[start..end.max(start)].trim_end_matches('\r')
    }

    /// The UTF-16 offsets of the source from a line and column to another (counted from 1, the
    /// last column included), as the parser gives them.
    fn range(&self, line: usize, column: usize, end_line: usize, end_column: usize) -> (usize, usize) {
        let from = self.offset(line, column.saturating_sub(1));
        let to = self.offset(end_line, end_column).max(from);
        (from, to)
    }

    fn offset(&self, line: usize, column: usize) -> usize {
        let start = self.starts.get(line.wrapping_sub(1)).copied().unwrap_or(self.text.len());
        let mut at = (start + column).min(self.text.len());
        while !self.text.is_char_boundary(at) {
            at -= 1;
        }
        self.text[..at].encode_utf16().count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(source: &str, placed: &Placed) -> String {
        let units: Vec<u16> = source.encode_utf16().collect();
        String::from_utf16_lossy(&units[placed.from..placed.to])
    }

    #[test]
    fn parts_are_found_where_they_are_written() {
        let source = "---\ntitle: T\n---\n\n# Café *menu*\n\nSee [the **list**](https://a.example/) \
                      and ![](p.png).\n\n:::image type=\"content\" source=\"x.png\" alt-text=\" \":::\n\n\
                      | A | |\n|---|---|\n| 1 | 2 |\n\n```\n# not a heading\n```\n";
        let parts = structure(source);
        let kinds: Vec<_> = parts.iter().map(|placed| &placed.part).collect();
        assert_eq!(
            kinds,
            [
                &Part::Heading { level: 1, text: "Café menu".into() },
                &Part::Link { text: "the list".into(), href: "https://a.example/".into() },
                &Part::Picture { alt: String::new(), source: "p.png".into(), attributes: None },
                &Part::Picture { alt: String::new(), source: "x.png".into(), attributes: None },
                &Part::Table { header: vec!["A".into(), String::new()] },
            ]
        );
        assert_eq!(at(source, &parts[0]), "# Café *menu*");
        assert_eq!(at(source, &parts[1]), "[the **list**](https://a.example/)");
        assert_eq!(at(source, &parts[2]), "![](p.png)");
        assert!(at(source, &parts[3]).starts_with(":::image") && at(source, &parts[3]).ends_with(":::"));
        assert!(at(source, &parts[4]).starts_with("| A | |"));
    }
}
