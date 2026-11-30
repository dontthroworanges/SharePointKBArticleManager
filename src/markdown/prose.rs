//! The prose in Markdown source, for checking its spelling in the Markdown view: the text a
//! reader sees, without the Markdown around it, at its place in the source.

use super::parse::{is_media_line, options};
use comrak::nodes::NodeValue;
use comrak::{Arena, Node, parse_document};

/// A run of text.
#[derive(Clone, Debug, PartialEq)]
pub struct ProseRun {
    /// Where it is in the source, in UTF-16 units (as the page counts).
    pub pos: usize,
    pub text: String,
    /// Only Markdown is between it and the run before, which may end in the same word.
    pub joined: bool,
}

/// The prose of each paragraph, heading and table cell. Front matter, code, math, HTML, link
/// addresses and pictures are left out.
pub fn prose(source: &str) -> Vec<Vec<ProseRun>> {
    let arena = Arena::new();
    let root = parse_document(&arena, source, &options());
    let source = Source::new(source);
    root.descendants()
        .filter(|node| {
            matches!(
                node.data().value,
                NodeValue::Paragraph | NodeValue::Heading(_) | NodeValue::TableCell
            )
        })
        .filter_map(|node| {
            let mut pieces = Vec::new();
            source.collect(node, &mut pieces);
            let runs = source.runs(pieces);
            (!runs.is_empty()).then_some(runs)
        })
        .collect()
}

/// Text from a byte offset in the source to another, and whether it follows on from the piece
/// before. It is as long as its source, unless it is one character written some other way.
struct Piece {
    start: usize,
    end: usize,
    text: String,
    joined: bool,
}

struct Source<'s> {
    text: &'s str,
    /// Where each line starts, in bytes and in UTF-16 units.
    lines: Vec<(usize, usize)>,
}

impl<'s> Source<'s> {
    fn new(text: &'s str) -> Self {
        let mut lines = vec![(0, 0)];
        let (mut bytes, mut units) = (0, 0);
        for line in text.split_inclusive('\n') {
            bytes += line.len();
            units += line.encode_utf16().count();
            lines.push((bytes, units));
        }
        Self { text, lines }
    }

    fn line(&self, index: usize) -> &'s str {
        let start_of = |index: usize| self.lines.get(index).map_or(self.text.len(), |line| line.0);
        &self.text[start_of(index)..start_of(index + 1)]
    }

    /// The byte offset `at` in UTF-16 units.
    fn units(&self, at: usize) -> usize {
        let line = self.lines.partition_point(|line| line.0 <= at) - 1;
        let (bytes, units) = self.lines[line];
        units + self.text[bytes..at].encode_utf16().count()
    }

    fn collect<'a>(&self, node: Node<'a>, pieces: &mut Vec<Piece>) {
        for child in node.children() {
            let data = child.data();
            match &data.value {
                NodeValue::Text(literal) => {
                    let start = data.sourcepos.start;
                    let line = start.line.saturating_sub(1);
                    let Some(&(line_start, _)) = self.lines.get(line) else {
                        continue;
                    };
                    if is_media_line(self.line(line)) {
                        continue;
                    }
                    let at = line_start + start.column.saturating_sub(1);
                    // The parser's columns are not always right (in tables with escaped bars,
                    // for one): then the text is looked for on its line.
                    let found = self.align(at, literal).or_else(|| {
                        let searched = self.line(line);
                        let past = pieces.last().map_or(0, |piece| {
                            piece.end.saturating_sub(line_start).min(searched.len())
                        });
                        let at = searched.get(past..)?.find(&**literal)?;
                        self.align(line_start + past + at, literal)
                    });
                    pieces.extend(found.into_iter().flatten());
                }
                NodeValue::Code(_)
                | NodeValue::Math(_)
                | NodeValue::HtmlInline(_)
                | NodeValue::Image(_) => {}
                _ => self.collect(child, pieces),
            }
        }
    }

    /// Where the text `literal` is in the source from `at`, which may have escapes (`\*`) and
    /// entities (`&amp;`) for some of its characters. `None` if it is not there.
    fn align(&self, at: usize, literal: &str) -> Option<Vec<Piece>> {
        let mut rest = self.text.get(at..)?.char_indices().peekable();
        let mut pieces: Vec<Piece> = Vec::new();
        for wanted in literal.chars() {
            let (mut start, mut found) = rest.next()?;
            let mut end = start + found.len_utf8();
            if found != wanted && found == '\\' {
                (start, found) = rest.next()?;
                end = start + found.len_utf8();
            }
            if found != wanted && found == '&' {
                let length = self.text[at + start..].find(';').filter(|&l| l < 40)?;
                end = start + length + 1;
                while rest.peek().is_some_and(|&(next, _)| next < end) {
                    rest.next();
                }
                found = wanted;
            }
            if found != wanted {
                return None;
            }
            let (start, end) = (at + start, at + end);
            match pieces.last_mut() {
                Some(piece)
                    if end - start == wanted.len_utf8()
                        && piece.end == start
                        && piece.end - piece.start == piece.text.len() =>
                {
                    piece.text.push(wanted);
                    piece.end = end;
                }
                _ => pieces.push(Piece {
                    start,
                    end,
                    text: wanted.to_string(),
                    joined: !pieces.is_empty(),
                }),
            }
        }
        Some(pieces)
    }

    fn runs(&self, pieces: Vec<Piece>) -> Vec<ProseRun> {
        let mut before: Option<usize> = None;
        pieces
            .into_iter()
            .map(|piece| {
                // "Share**Point**" is one word.
                let between = before.and_then(|end| self.text.get(end..piece.start));
                let joined = piece.joined
                    || between.is_some_and(|text| text.chars().all(|c| "*_~=".contains(c)));
                before = Some(piece.end);
                ProseRun {
                    pos: self.units(piece.start),
                    text: piece.text,
                    joined,
                }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each paragraph's text, checking that every run is where it says it is.
    fn texts(source: &str) -> Vec<String> {
        let units: Vec<u16> = source.encode_utf16().collect();
        prose(source)
            .iter()
            .map(|runs| {
                let mut text = String::new();
                for run in runs {
                    let length = run.text.encode_utf16().count();
                    let there = String::from_utf16_lossy(&units[run.pos..run.pos + length]);
                    assert!(there == run.text || there == "&", "{there:?} {run:?}");
                    if !run.joined && !text.is_empty() {
                        text.push('|');
                    }
                    text.push_str(&run.text);
                }
                text
            })
            .collect()
    }

    #[test]
    fn only_prose_is_checked() {
        let source = "---\ntitle: Nott this\n---\n\n# Headin é😀 one\n\nSome `code`, $x$ and \
            [a link](https://exmple.com) <b>bold</b>\n\n```\ncodee\n```\n\n\
            :::image type=\"content\" source=\"x\" alt-text=\"altt\":::\n\n- item\n  - [ ] nestd\n\n\
            > quoted\n> lines\n\n![pictur](x.png)\n";
        assert_eq!(
            texts(source),
            [
                "Headin é😀 one",
                "Some |, | and |a link| |bold",
                "item",
                "nestd",
                "quoted|lines"
            ]
        );
    }

    #[test]
    fn markdown_inside_a_word_does_not_split_it() {
        assert_eq!(
            texts("Share**Point** a\\*b don&rsquo;t ==hig==h ~~x~~\n"),
            ["SharePoint a*b don\u{2019}t high x"]
        );
    }

    #[test]
    fn tables_are_checked_cell_by_cell() {
        assert_eq!(
            texts("| One | Two |\n| --- | --- |\n| a \\| b | **worrd** cell |\n"),
            ["One", "Two", "a | b", "worrd cell"]
        );
    }

    #[test]
    fn links_to_pages_are_prose() {
        assert_eq!(texts("See [[Lockd out]] now\n"), ["See |Lockd out| now"]);
    }

    #[test]
    fn samples_have_their_prose_found() {
        for file in std::fs::read_dir("samples").unwrap() {
            let text = std::fs::read_to_string(file.unwrap().path()).unwrap();
            assert!(!texts(&text.replace("\r\n", "\n")).is_empty());
        }
    }
}
