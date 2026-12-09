//! Finishing touches to an OpenDocument Text file from Pandoc: its headings, normal text and
//! title in the text theme in use, as `docx` does for a Word document.
//!
//! Pandoc's own styles are kept for everything else. OpenDocument takes a font's weight as a
//! number, so a theme's semibold needs no face with a name of its own, as Word's does.

use crate::themes::{TextStyle, Theme};
use std::io::{Cursor, Read, Write};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

/// The size of the document's title (from its properties), in pixels: a little larger than
/// Heading 1, as in a Word document.
const TITLE_SIZE: f32 = 32.0;
/// The names the theme's fonts are declared under, numbered: unlike any of Pandoc's.
const FONT_NAME: &str = "KB Theme Font ";

/// The document with the text of `theme`.
pub fn finish(document: &[u8], theme: &Theme) -> Result<Vec<u8>, String> {
    let mut archive = ZipArchive::new(Cursor::new(document)).map_err(|e| e.to_string())?;
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    let mut themed = false;
    for index in 0..archive.len() {
        let mut file = archive.by_index(index).map_err(|e| e.to_string())?;
        let name = file.name().map_err(|e| e.to_string())?.into_owned();
        if name != "styles.xml" {
            // Everything else as it is: the "mimetype" file stays first and uncompressed.
            writer.raw_copy_file(file).map_err(|e| e.to_string())?;
            continue;
        }
        let mut xml = String::new();
        file.read_to_string(&mut xml).map_err(|e| e.to_string())?;
        writer.start_file(name, options).map_err(|e| e.to_string())?;
        writer
            .write_all(apply_theme(&xml, theme).as_bytes())
            .map_err(|e| e.to_string())?;
        themed = true;
    }
    if !themed {
        return Err("it has no styles".into());
    }
    let finished = writer.finish().map_err(|e| e.to_string())?;
    Ok(finished.into_inner())
}

/// Gives the styles of headings, normal text and the title the theme's text. Quotes, code and
/// the rest follow normal text where Pandoc's styles do not say otherwise.
fn apply_theme(xml: &str, theme: &Theme) -> String {
    // The theme's fonts, each declared once.
    let mut fonts: Vec<&str> = Vec::new();
    for style in &theme.styles {
        if !fonts.contains(&style.font.as_str()) {
            fonts.push(&style.font);
        }
    }
    let font_name = |style: &TextStyle| {
        let number = fonts.iter().position(|font| *font == style.font).unwrap_or(0) + 1;
        format!("{FONT_NAME}{number}")
    };
    let declarations: String = fonts
        .iter()
        .enumerate()
        .map(|(index, font)| {
            format!(
                "<style:font-face style:name=\"{FONT_NAME}{}\" svg:font-family=\"{}\" />",
                index + 1,
                escaped(&format!("'{font}'"))
            )
        })
        .collect();
    let mut xml = match xml.find("</office:font-face-decls>") {
        Some(end) => format!("{}{declarations}{}", &xml[..end], &xml[end..]),
        None => match xml.find("<office:styles>") {
            Some(start) => format!(
                "{}<office:font-face-decls>{declarations}</office:font-face-decls>{}",
                &xml[..start],
                &xml[start..]
            ),
            None => return xml.to_string(),
        },
    };

    let text = |style: &TextStyle| text_properties(style, &font_name(style));
    // Normal text, which the others (lists, tables, quotes…) are based on.
    xml = set_properties(&xml, "Standard", "style:text-properties", &text(theme.paragraph()));
    for (index, style) in theme.styles[..6].iter().enumerate() {
        let id = format!("Heading_20_{}", index + 1);
        xml = set_properties(&xml, &id, "style:text-properties", &text(style));
        // Room above and below in proportion to the size, as in a Word document.
        let points = points(style);
        xml = set_properties(
            &xml,
            &id,
            "style:paragraph-properties",
            &format!(
                "<style:paragraph-properties fo:margin-top=\"{points}pt\" fo:margin-bottom=\"{}pt\" \
                 style:contextual-spacing=\"false\" fo:keep-with-next=\"always\" />",
                (points * 0.4 * 10.0).round() / 10.0
            ),
        );
    }
    // The title: Heading 1's look, a little larger.
    let title = TextStyle {
        size: TITLE_SIZE.max(theme.styles[0].size),
        ..theme.styles[0].clone()
    };
    set_properties(&xml, "Title", "style:text-properties", &text(&title))
}

/// A size in points, from CSS pixels.
fn points(style: &TextStyle) -> f32 {
    (style.size * 0.75 * 10.0).round() / 10.0
}

fn text_properties(style: &TextStyle, font_name: &str) -> String {
    let [red, green, blue] = style.color;
    let size = points(style);
    let weight = match style.weight {
        400 => "normal".to_string(),
        700 => "bold".to_string(),
        weight => weight.to_string(),
    };
    format!(
        "<style:text-properties style:font-name=\"{font_name}\" fo:font-size=\"{size}pt\" \
         fo:font-weight=\"{weight}\" fo:color=\"#{red:02x}{green:02x}{blue:02x}\" \
         style:font-size-asian=\"{size}pt\" style:font-weight-asian=\"{weight}\" \
         style:font-size-complex=\"{size}pt\" style:font-weight-complex=\"{weight}\" />"
    )
}

/// Where the paragraph style `id` is, from its start to its end.
fn style_range(xml: &str, id: &str) -> Option<std::ops::Range<usize>> {
    let start = xml.find(&format!("<style:style style:name=\"{id}\" "))?;
    let open_end = start + xml[start..].find('>')? + 1;
    if xml[..open_end].ends_with("/>") {
        return Some(start..open_end);
    }
    const END: &str = "</style:style>";
    let end = open_end + xml[open_end..].find(END)? + END.len();
    Some(start..end)
}

/// Gives the style `id` these properties (a whole `name` element) in place of its own.
fn set_properties(xml: &str, id: &str, name: &str, properties: &str) -> String {
    let Some(range) = style_range(xml, id) else {
        return xml.to_string();
    };
    let style = &xml[range.clone()];
    let changed = match style.strip_suffix("/>") {
        // An empty style: it gets a body.
        Some(open) => format!("{}>{properties}</style:style>", open.trim_end()),
        None => {
            let open = format!("<{name}");
            let without = match style.find(&format!("{open} ")).or_else(|| style.find(&format!("{open}/"))) {
                Some(start) => {
                    // Pandoc's properties have no elements in them.
                    match style[start..].find("/>") {
                        Some(end) => format!("{}{}", &style[..start], &style[start + end + 2..]),
                        None => style.to_string(),
                    }
                }
                None => style.to_string(),
            };
            let end = without.len() - "</style:style>".len();
            format!("{}{properties}{}", &without[..end], &without[end..])
        }
    };
    format!("{}{changed}{}", &xml[..range.start], &xml[range.end..])
}

fn escaped(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::themes;

    const STYLES: &str = "<office:document-styles><office:font-face-decls>\
        <style:font-face style:name=\"Courier New\" svg:font-family=\"&#39;Courier New&#39;\" />\
        </office:font-face-decls><office:styles>\
        <style:style style:name=\"Standard\" style:family=\"paragraph\" style:class=\"text\" />\
        <style:style style:name=\"Heading_20_1\" style:family=\"paragraph\">\
        <style:text-properties fo:font-size=\"115%\" fo:font-weight=\"bold\" /></style:style>\
        <style:style style:name=\"Heading_20_3\" style:family=\"paragraph\">\
        <style:text-properties fo:font-size=\"101%\" /></style:style>\
        <style:style style:name=\"Title\" style:family=\"paragraph\">\
        <style:paragraph-properties fo:text-align=\"center\" />\
        <style:text-properties fo:font-size=\"28pt\" /></style:style>\
        <style:style style:name=\"Quotations\" style:family=\"paragraph\" />\
        </office:styles></office:document-styles>";

    fn style<'a>(xml: &'a str, id: &str) -> &'a str {
        &xml[style_range(xml, id).unwrap()]
    }

    #[test]
    fn the_sharepoint_theme_reaches_headings_text_and_title() {
        let xml = apply_theme(STYLES, &Theme::sharepoint());
        assert!(xml.contains(
            "<style:font-face style:name=\"KB Theme Font 1\" svg:font-family=\"&apos;Segoe UI&apos;\" />\
             </office:font-face-decls>"
        ));
        let heading = style(&xml, "Heading_20_1");
        assert!(heading.contains("fo:font-size=\"21pt\" fo:font-weight=\"600\""), "{heading}");
        assert!(heading.contains("fo:color=\"#323130\"") && !heading.contains("115%"));
        assert!(heading.contains("fo:margin-top=\"21pt\" fo:margin-bottom=\"8.4pt\""));
        let text = style(&xml, "Standard");
        assert!(text.contains("fo:font-size=\"10.5pt\" fo:font-weight=\"normal\""), "{text}");
        assert!(text.ends_with("/></style:style>"));
        let title = style(&xml, "Title");
        assert!(title.contains("fo:text-align=\"center\"") && title.contains("fo:font-size=\"24pt\""));
        assert!(!title.contains("28pt"));
        assert_eq!(style(&xml, "Quotations"), style(STYLES, "Quotations"));
    }

    #[test]
    fn a_brand_theme_has_a_font_for_each_family() {
        let mut theme = Theme::sharepoint();
        theme.styles[2] = TextStyle {
            font: "Georgia".into(),
            color: [0x00, 0x33, 0x66],
            weight: 700,
            size: 22.0,
        };
        theme.styles[themes::PARAGRAPH].font = "Arial".into();
        let xml = apply_theme(STYLES, &theme);
        assert!(xml.contains("style:name=\"KB Theme Font 2\" svg:font-family=\"&apos;Georgia&apos;\""));
        assert!(xml.contains("style:name=\"KB Theme Font 3\" svg:font-family=\"&apos;Arial&apos;\""));
        let heading = style(&xml, "Heading_20_3");
        assert!(heading.contains("style:font-name=\"KB Theme Font 2\""), "{heading}");
        assert!(heading.contains("fo:font-weight=\"bold\" fo:color=\"#003366\""));
        assert!(heading.contains("fo:font-size=\"16.5pt\"") && !heading.contains("101%"));
        assert!(style(&xml, "Standard").contains("style:font-name=\"KB Theme Font 3\""));
        assert!(finish(b"not a document", &theme).is_err());
    }
}
