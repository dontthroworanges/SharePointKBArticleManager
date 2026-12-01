//! Finishing touches to a Word document from Pandoc, for what its styles cannot say, so that it
//! looks as the page does in the editor (see `web/editor.css`).

use std::io::{Cursor, Read, Write};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

/// The size of normal text in assets/word-reference.docx, in half points (as Word has sizes):
/// 14px. Only what is the size of normal text has it.
const BODY_SIZE: u32 = 21;
/// Each level of a list indents 24px, in twentieths of a point; Pandoc's are this, whatever the
/// styles say.
const LIST_INDENT: u32 = 360;
const PANDOC_LIST_INDENT: u32 = 720;

/// The document with the finishing touches. `body_size` is the size of normal text in points.
pub fn finish(document: &[u8], body_size: f32) -> Result<Vec<u8>, String> {
    let mut archive = ZipArchive::new(Cursor::new(document)).map_err(|e| e.to_string())?;
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    for index in 0..archive.len() {
        let mut file = archive.by_index(index).map_err(|e| e.to_string())?;
        let name = file.name().map_err(|e| e.to_string())?.into_owned();
        let change: &dyn Fn(&str) -> String = match name.as_str() {
            "word/document.xml" => &start_at_the_top,
            "word/numbering.xml" => &indent_lists,
            "word/styles.xml" => &|xml| set_body_size(xml, body_size),
            _ => {
                // Everything else as it is.
                writer.raw_copy_file(file).map_err(|e| e.to_string())?;
                continue;
            }
        };
        let mut xml = String::new();
        file.read_to_string(&mut xml).map_err(|e| e.to_string())?;
        writer.start_file(name, options).map_err(|e| e.to_string())?;
        writer
            .write_all(change(&xml).as_bytes())
            .map_err(|e| e.to_string())?;
    }
    let finished = writer.finish().map_err(|e| e.to_string())?;
    Ok(finished.into_inner())
}

/// Takes away the space before the first paragraph: it starts at the margin, as in the editor.
/// (Lists have none.)
fn start_at_the_top(xml: &str) -> String {
    let first = || {
        let body = xml.find("<w:body>")? + "<w:body>".len();
        let start = body + xml[body..].find("<w:p>")?;
        // Nothing but places to link to comes before it: not a table, say.
        let before = xml[body..start].trim();
        let only_places = before
            .split('<')
            .skip(1)
            .all(|tag| tag.starts_with("w:bookmark"));
        let style = xml[start..].strip_prefix("<w:p><w:pPr><w:pStyle ")?;
        let end = style.find("/></w:pPr>")?;
        // The end of the style, with nothing else in the paragraph's properties.
        (only_places && !style[..end].contains('<')).then(|| xml.len() - style.len() + end + 2)
    };
    match first() {
        Some(place) => format!(
            "{}<w:spacing w:before=\"0\" />{}",
            &xml[..place],
            &xml[place..]
        ),
        None => xml.to_string(),
    }
}

/// Gives the levels of lists the editor's indent.
fn indent_lists(xml: &str) -> String {
    const START: &str = "<w:ind w:left=\"";
    let mut parts = xml.split(START);
    let mut out = parts.next().unwrap_or_default().to_string();
    for part in parts {
        out += START;
        let level = part
            .split_once("\" w:hanging=\"")
            .and_then(|(left, rest)| Some((left, rest.split_once('"')?.1)))
            .and_then(|(left, rest)| Some((left.parse::<u32>().ok()?, rest)))
            .filter(|(left, _)| *left > 0 && left.is_multiple_of(PANDOC_LIST_INDENT));
        match level {
            Some((left, rest)) => {
                let left = left / PANDOC_LIST_INDENT * LIST_INDENT;
                out += &format!("{left}\" w:hanging=\"{LIST_INDENT}\"{rest}");
            }
            None => out += part,
        }
    }
    out
}

/// Gives normal text the size chosen in Settings.
fn set_body_size(xml: &str, points: f32) -> String {
    let size = (points * 2.0).round() as u32;
    let mut xml = xml.to_string();
    for tag in ["w:sz", "w:szCs"] {
        xml = xml.replace(
            &format!("<{tag} w:val=\"{BODY_SIZE}\""),
            &format!("<{tag} w:val=\"{size}\""),
        );
    }
    xml
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_paragraph_starts_at_the_top() {
        let heading = "<w:p><w:pPr><w:pStyle w:val=\"Heading1\" /></w:pPr><w:r /></w:p>";
        let changed = "<w:p><w:pPr><w:pStyle w:val=\"Heading1\" /><w:spacing w:before=\"0\" />\
                       </w:pPr><w:r /></w:p>";
        for before in ["", "  \n", "<w:bookmarkStart w:id=\"1\" w:name=\"a\" />"] {
            assert_eq!(
                start_at_the_top(&format!("<w:body>{before}{heading}{heading}</w:body>")),
                format!("<w:body>{before}{changed}{heading}</w:body>")
            );
        }
        for other in [
            format!("<w:body><w:tbl>{heading}</w:tbl></w:body>"),
            "<w:body><w:p><w:pPr><w:pStyle w:val=\"a\" /><w:numPr /></w:pPr></w:p></w:body>".into(),
            "<w:body><w:p><w:r /></w:p></w:body>".into(),
            "<w:body></w:body>".into(),
        ] {
            assert_eq!(start_at_the_top(&other), other);
        }
    }

    #[test]
    fn lists_indent_as_in_the_editor() {
        assert_eq!(
            indent_lists(
                "a<w:ind w:left=\"720\" w:hanging=\"480\" />b<w:ind w:left=\"1440\" \
                 w:hanging=\"360\" />c<w:ind w:left=\"100\" w:hanging=\"5\" />"
            ),
            "a<w:ind w:left=\"360\" w:hanging=\"360\" />b<w:ind w:left=\"720\" \
             w:hanging=\"360\" />c<w:ind w:left=\"100\" w:hanging=\"5\" />"
        );
    }

    #[test]
    fn only_normal_text_changes_size() {
        let xml = "<w:sz w:val=\"21\" /><w:szCs w:val=\"21\" /><w:sz w:val=\"42\" />";
        assert_eq!(set_body_size(xml, 10.5), xml);
        assert_eq!(
            set_body_size(xml, 12.0),
            "<w:sz w:val=\"24\" /><w:szCs w:val=\"24\" /><w:sz w:val=\"42\" />"
        );
    }

    #[test]
    fn the_reference_document_has_the_size_of_normal_text() {
        let reference = include_bytes!("../assets/word-reference.docx");
        let styles = |document: &[u8]| {
            let mut archive = ZipArchive::new(Cursor::new(document)).unwrap();
            let mut xml = String::new();
            let mut file = archive.by_name("word/styles.xml").unwrap();
            file.read_to_string(&mut xml).unwrap();
            xml
        };
        assert!(styles(reference).contains("<w:sz w:val=\"21\""));
        let finished = finish(reference, 12.0).unwrap();
        assert!(!styles(&finished).contains("<w:sz w:val=\"21\""));
        assert!(finish(b"not a document", 12.0).is_err());
    }
}
