//! Finishing touches to a Word document from Pandoc, for what its styles cannot say, so that it
//! looks as the page does in the editor (see `web/editor.css`), in the text theme in use.

use crate::themes::{self, TextStyle, Theme};
use std::io::{Cursor, Read, Write};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

/// Each level of a list indents 24px, in twentieths of a point; Pandoc's are this, whatever the
/// styles say.
const LIST_INDENT: u32 = 360;
const PANDOC_LIST_INDENT: u32 = 720;
/// The size of the document's title (from its properties), in pixels, as in the reference
/// document: a little larger than Heading 1.
const TITLE_SIZE: f32 = 32.0;

/// The document with the finishing touches, and the text of `theme`. `has_family` says whether
/// a font family is installed, to find the faces of a font that have names of their own.
pub fn finish(
    document: &[u8],
    theme: &Theme,
    has_family: &dyn Fn(&str) -> bool,
) -> Result<Vec<u8>, String> {
    let mut archive = ZipArchive::new(Cursor::new(document)).map_err(|e| e.to_string())?;
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    for index in 0..archive.len() {
        let mut file = archive.by_index(index).map_err(|e| e.to_string())?;
        let name = file.name().map_err(|e| e.to_string())?.into_owned();
        let change: &dyn Fn(&str) -> String = match name.as_str() {
            "word/document.xml" => &start_at_the_top,
            "word/numbering.xml" => &indent_lists,
            "word/styles.xml" => &|xml| apply_theme(xml, theme, has_family),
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

/// Gives the styles of headings, normal text and the title the theme's text. Quotes (BlockText)
/// are not themed: they keep the reference's muted grey, and follow normal text otherwise.
fn apply_theme(xml: &str, theme: &Theme, has_family: &dyn Fn(&str) -> bool) -> String {
    let run = |style: &TextStyle| run_properties(style, has_family);
    // Normal text, which the others (lists, tables, links…) are based on.
    let mut xml = set_default_run(xml, &run(theme.paragraph()));
    for (index, style) in theme.styles[..6].iter().enumerate() {
        let level = index + 1;
        xml = set_style_run(&xml, &format!("Heading{level}"), &run(style));
        xml = set_style_run(&xml, &format!("Heading{level}Char"), &run(style));
        // Room above and below in proportion to the size, as in tools/word-reference.ps1.
        let half_points = half_points(style);
        xml = set_style_spacing(
            &xml,
            &format!("Heading{level}"),
            &format!(
                "<w:spacing w:before=\"{}\" w:after=\"{}\" w:line=\"235\" w:lineRule=\"auto\" />",
                half_points * 10,
                half_points * 4
            ),
        );
    }
    // The title: Heading 1's look, a little larger.
    let title = TextStyle {
        size: TITLE_SIZE.max(theme.styles[0].size),
        ..theme.styles[0].clone()
    };
    for id in ["Title", "TitleChar"] {
        xml = set_style_run(&xml, id, &run(&title));
    }
    xml
}

/// A size as Word has it, in half points.
fn half_points(style: &TextStyle) -> u32 {
    (style.points() * 2.0).round() as u32
}

/// The properties of a run of text in a style: font, weight, color and size, in the order
/// Word's schema has them.
fn run_properties(style: &TextStyle, has_family: &dyn Fn(&str) -> bool) -> String {
    let (font, bold) = word_face(&style.font, style.weight, has_family);
    let base = themes::clean_font(&style.font);
    let bold = if bold { "<w:b /><w:bCs />" } else { "" };
    let color = style.color_text()[1..].to_ascii_uppercase();
    let size = half_points(style);
    format!(
        "<w:rFonts w:ascii=\"{font}\" w:hAnsi=\"{font}\" w:eastAsia=\"{base}\" w:cs=\"{font}\" />\
         {bold}<w:color w:val=\"{color}\" /><w:sz w:val=\"{size}\" /><w:szCs w:val=\"{size}\" />"
    )
}

/// Word has text bold or not; other weights are faces of their own, such as "Segoe UI
/// Semibold", where Windows has them. The font to use for a weight, and whether to make it bold:
/// a face of that weight if one is installed, else the font, bold from Semibold up.
fn word_face(font: &str, weight: u16, has_family: &dyn Fn(&str) -> bool) -> (String, bool) {
    let font = themes::clean_font(font);
    let names: &[&str] = match weight {
        100 => &["Thin", "Hairline"],
        200 => &["ExtraLight", "Extra Light", "UltraLight", "Ultra Light"],
        300 => &["Light"],
        350 => &["Semilight", "SemiLight"],
        500 => &["Medium"],
        600 => &["Semibold", "SemiBold", "Semi Bold", "DemiBold", "Demibold", "Demi Bold"],
        800 => &["ExtraBold", "Extra Bold", "UltraBold", "Ultra Bold"],
        900 => &["Black", "Heavy"],
        _ => &[],
    };
    names
        .iter()
        .map(|name| format!("{font} {name}"))
        .find(|face| has_family(face))
        .map(|face| (face, false))
        .unwrap_or_else(|| (font, weight >= 600))
}

/// The part of `xml` that is the style with this ID: from `<w:style` to `</w:style>`.
fn style_range(xml: &str, id: &str) -> Option<std::ops::Range<usize>> {
    let at = xml.find(&format!("w:styleId=\"{id}\""))?;
    let start = xml[..at].rfind("<w:style ")?;
    let end = at + xml[at..].find("</w:style>")?;
    Some(start..end)
}

/// `xml` with the style's run properties (its `<w:rPr>`) as given. Unchanged if there is no
/// such style.
fn set_style_run(xml: &str, id: &str, run: &str) -> String {
    let Some(range) = style_range(xml, id) else {
        return xml.to_string();
    };
    let style = &xml[range.clone()];
    let properties = format!("<w:rPr>{run}</w:rPr>");
    let changed = match element_range(style, "w:rPr") {
        Some(old) => format!("{}{properties}{}", &style[..old.start], &style[old.end..]),
        // Run properties come last in a style.
        None => format!("{style}{properties}"),
    };
    format!("{}{changed}{}", &xml[..range.start], &xml[range.end..])
}

/// `xml` with the style's paragraph spacing (its `<w:spacing />`) replaced, if it has one.
fn set_style_spacing(xml: &str, id: &str, spacing: &str) -> String {
    let Some(range) = style_range(xml, id) else {
        return xml.to_string();
    };
    let style = &xml[range.clone()];
    let Some(start) = style.find("<w:spacing ") else {
        return xml.to_string();
    };
    let Some(end) = style[start..].find("/>").map(|end| start + end + 2) else {
        return xml.to_string();
    };
    let changed = format!("{}{spacing}{}", &style[..start], &style[end..]);
    format!("{}{changed}{}", &xml[..range.start], &xml[range.end..])
}

/// `xml` with the document's default run properties as given, keeping their language.
fn set_default_run(xml: &str, run: &str) -> String {
    let Some(defaults) = element_range(xml, "w:rPrDefault") else {
        return xml.to_string();
    };
    let old = &xml[defaults.clone()];
    let language = old
        .find("<w:lang ")
        .and_then(|start| Some(&old[start..start + old[start..].find("/>")? + 2]))
        .unwrap_or_default();
    format!(
        "{}<w:rPrDefault><w:rPr>{run}{language}</w:rPr></w:rPrDefault>{}",
        &xml[..defaults.start],
        &xml[defaults.end..]
    )
}

/// Where the first element of this name is in `xml`, from its start tag to its end tag.
fn element_range(xml: &str, name: &str) -> Option<std::ops::Range<usize>> {
    let open = format!("<{name}");
    let close = format!("</{name}>");
    let mut from = 0;
    // Not an element whose name starts with this one's (`w:rPrDefault` for `w:rPr`).
    let start = loop {
        let at = from + xml[from..].find(&open)?;
        match xml[at + open.len()..].chars().next() {
            Some(' ' | '>' | '/') => break at,
            _ => from = at + open.len(),
        }
    };
    let tag_end = start + xml[start..].find('>')?;
    if xml[..tag_end].ends_with('/') {
        return Some(start..tag_end + 1);
    }
    let end = tag_end + xml[tag_end..].find(&close)? + close.len();
    Some(start..end)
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

    /// Segoe UI's named faces, as Windows has them.
    fn segoe(family: &str) -> bool {
        ["Segoe UI Semibold", "Segoe UI Light", "Segoe UI Black"].contains(&family)
    }

    #[test]
    fn weights_use_named_faces_or_bold() {
        assert_eq!(word_face("Segoe UI", 600, &segoe), ("Segoe UI Semibold".into(), false));
        assert_eq!(word_face("Segoe UI", 300, &segoe), ("Segoe UI Light".into(), false));
        assert_eq!(word_face("Segoe UI", 700, &segoe), ("Segoe UI".into(), true));
        assert_eq!(word_face("Segoe UI", 400, &segoe), ("Segoe UI".into(), false));
        assert_eq!(word_face("Georgia", 600, &segoe), ("Georgia".into(), true));
        assert_eq!(word_face("Georgia", 500, &segoe), ("Georgia".into(), false));
        assert_eq!(word_face("Georgia", 900, &segoe), ("Georgia".into(), true));
    }

    #[test]
    fn a_style_gets_new_run_properties() {
        let xml = "<w:styles><w:style w:styleId=\"Heading1\"><w:pPr><w:spacing w:before=\"1\" \
                   w:after=\"2\" /></w:pPr><w:rPr><w:sz w:val=\"42\" /></w:rPr></w:style>\
                   <w:style w:styleId=\"Heading1Char\"><w:name w:val=\"x\" /></w:style></w:styles>";
        let changed = set_style_run(xml, "Heading1", "<w:b />");
        assert!(changed.contains("</w:pPr><w:rPr><w:b /></w:rPr></w:style>"));
        assert!(!changed.contains("42"));
        // One without run properties gets them; one that is not there changes nothing.
        let changed = set_style_run(&changed, "Heading1Char", "<w:i />");
        assert!(changed.contains("<w:name w:val=\"x\" /><w:rPr><w:i /></w:rPr></w:style>"));
        assert_eq!(set_style_run(xml, "Heading9", "<w:b />"), xml);
        let spaced = set_style_spacing(xml, "Heading1", "<w:spacing />");
        assert!(spaced.contains("<w:pPr><w:spacing /></w:pPr>"));
    }

    #[test]
    fn the_defaults_keep_their_language() {
        let xml = "<w:docDefaults><w:rPrDefault>\n <w:rPr>\n <w:sz w:val=\"21\" />\
                   <w:lang w:val=\"en-US\" />\n</w:rPr>\n</w:rPrDefault><w:pPrDefault /></w:docDefaults>";
        assert_eq!(
            set_default_run(xml, "<w:b />"),
            "<w:docDefaults><w:rPrDefault><w:rPr><w:b /><w:lang w:val=\"en-US\" /></w:rPr>\
             </w:rPrDefault><w:pPrDefault /></w:docDefaults>"
        );
    }

    fn styles(document: &[u8]) -> String {
        let mut archive = ZipArchive::new(Cursor::new(document)).unwrap();
        let mut xml = String::new();
        let mut file = archive.by_name("word/styles.xml").unwrap();
        file.read_to_string(&mut xml).unwrap();
        xml
    }

    #[test]
    fn the_sharepoint_theme_keeps_the_reference_look() {
        let reference = include_bytes!("../assets/word-reference.docx");
        let finished = styles(&finish(reference, &Theme::sharepoint(), &segoe).unwrap());
        let heading = &finished[style_range(&finished, "Heading1").unwrap()];
        assert!(heading.contains("w:ascii=\"Segoe UI Semibold\""));
        assert!(heading.contains("<w:sz w:val=\"42\" />") && !heading.contains("<w:b />"));
        assert!(heading.contains("w:before=\"420\" w:after=\"168\""));
        let quote = &finished[style_range(&finished, "BlockText").unwrap()];
        assert!(quote.contains("<w:color w:val=\"605E5C\" />"));
        let defaults = &finished[element_range(&finished, "w:rPrDefault").unwrap()];
        assert!(defaults.contains("<w:sz w:val=\"21\" />") && defaults.contains("<w:lang "));
        assert!(finish(b"not a document", &Theme::sharepoint(), &segoe).is_err());
    }

    #[test]
    fn a_brand_theme_reaches_every_style() {
        let mut theme = Theme::sharepoint();
        theme.styles[2] = TextStyle {
            font: "Georgia".into(),
            color: [0x00, 0x33, 0x66],
            weight: 700,
            size: 22.0,
        };
        theme.styles[themes::PARAGRAPH].font = "Arial".into();
        theme.styles[themes::PARAGRAPH].size = 16.0;
        let reference = include_bytes!("../assets/word-reference.docx");
        let finished = styles(&finish(reference, &theme, &segoe).unwrap());
        for id in ["Heading3", "Heading3Char"] {
            let style = &finished[style_range(&finished, id).unwrap()];
            assert!(style.contains("w:ascii=\"Georgia\""), "{id}");
            assert!(style.contains("<w:b /><w:bCs /><w:color w:val=\"003366\" />"), "{id}");
            assert!(style.contains("<w:sz w:val=\"33\" />"), "{id}");
        }
        let defaults = &finished[element_range(&finished, "w:rPrDefault").unwrap()];
        assert!(defaults.contains("w:ascii=\"Arial\"") && defaults.contains("<w:sz w:val=\"24\" />"));
        // Quotes are not themed: the reference's grey, with no font or size of their own.
        let quote = &finished[style_range(&finished, "BlockText").unwrap()];
        assert!(quote.contains("<w:color w:val=\"605E5C\" />"));
        assert!(!quote.contains("<w:sz ") && !quote.contains("<w:rFonts "));
    }
}
