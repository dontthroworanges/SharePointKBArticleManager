//! Review › Check Accessibility: what in the page would keep a reader who uses assistive
//! technology from reading it, as Word's Accessibility Checker finds it, against WCAG 2.1 AA.
//!
//! The check looks at the page's parts (see `crate::markdown::structure`): from the visual
//! editor, as the page sends them, at its positions; from the Markdown view, as the source has
//! them, at offsets in it. So each issue can be gone to in either view.

use crate::markdown::{Part, Placed, Properties, is_video, structure};
use crate::themes::{PARAGRAPH, PARTS, Theme};
use serde_json::Value;

/// How much an issue matters, as Word ranks them.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Severity {
    /// Content that is very hard or impossible to read with a disability: fails WCAG 2.1 AA.
    Error,
    /// Content that is hard to read in most cases.
    Warning,
    /// Content that could be easier to read.
    Tip,
}

impl Severity {
    pub fn name(self) -> &'static str {
        match self {
            Self::Error => "Error",
            Self::Warning => "Warning",
            Self::Tip => "Tip",
        }
    }
}

/// What is wrong, in order of how much it matters.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Rule {
    MissingAltText,
    EmptyTableHeader,
    LowContrast,
    MissingColumnHeader,
    SkippedHeading,
    EmptyHeading,
    UnclearLink,
    FileNameAltText,
    AddressAsLinkText,
    NoTitle,
}

impl Rule {
    pub fn severity(self) -> Severity {
        match self {
            Self::MissingAltText | Self::EmptyTableHeader | Self::LowContrast => Severity::Error,
            Self::MissingColumnHeader
            | Self::SkippedHeading
            | Self::EmptyHeading
            | Self::UnclearLink
            | Self::FileNameAltText => {
                Severity::Warning
            }
            Self::AddressAsLinkText | Self::NoTitle => Severity::Tip,
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::MissingAltText => "Missing alternative text",
            Self::EmptyTableHeader => "Table has no header row",
            Self::MissingColumnHeader => "Table column has no header",
            Self::LowContrast => "Hard-to-read text contrast",
            Self::SkippedHeading => "Skipped heading level",
            Self::EmptyHeading => "Empty heading",
            Self::UnclearLink => "Unclear link text",
            Self::FileNameAltText => "Alt text is a file name",
            Self::AddressAsLinkText => "Link text is a web address",
            Self::NoTitle => "No document title",
        }
    }

    /// Why it matters and how to fix it.
    pub fn advice(self) -> &'static str {
        match self {
            Self::MissingAltText => {
                "Screen readers have nothing to say for it. Describe what it shows, or why it is \
                 there, in its alt text."
            }
            Self::EmptyTableHeader => {
                "Screen readers name each cell by its column's header. Give every column a header."
            }
            Self::MissingColumnHeader => {
                "Screen readers name each cell by its column's header, so this column's cells go \
                 unnamed. Type a header in the column's first row."
            }
            Self::LowContrast => {
                "Text this light on a white page is hard to read for many people. Choose a darker \
                 color in the text theme."
            }
            Self::SkippedHeading => {
                "Readers move through the page by its headings, and a skipped level looks like a \
                 missing section. Use the next level down."
            }
            Self::EmptyHeading => {
                "Screen readers announce a heading with nothing in it. Give it text, or make it a \
                 paragraph."
            }
            Self::UnclearLink => {
                "Readers often list a page's links on their own, and this text does not say where \
                 the link goes. Describe its destination instead."
            }
            Self::FileNameAltText => {
                "A file name says little about the picture. Describe what it shows instead."
            }
            Self::AddressAsLinkText => {
                "Screen readers read a web address out character by character. Describe where \
                 the link goes instead."
            }
            Self::NoTitle => {
                "Exports and their PDFs are named by the file name when the page has no title. Add a \
                 Heading 1, or a title in Document Properties."
            }
        }
    }
}

/// A command that fixes an issue, besides going to it.
#[derive(Clone, Debug, PartialEq)]
pub enum Fix {
    /// The picture dialog, for the picture at this page position, with its attributes.
    EditPicture(i32, Vec<(String, String)>),
    ThemeManager,
    Properties,
}

impl Fix {
    pub fn label(&self) -> &'static str {
        match self {
            Self::EditPicture(..) => "Edit alt text",
            Self::ThemeManager => "Open Theme Manager",
            Self::Properties => "Document Properties",
        }
    }
}

/// Something in the page to fix.
#[derive(Clone, Debug, PartialEq)]
pub struct Issue {
    pub rule: Rule,
    /// What it is about, such as the link's text.
    pub detail: String,
    /// Where it is in the page.
    pub place: Option<(i32, i32)>,
    pub fix: Option<Fix>,
}

/// Link text that says nothing about where a link goes.
const UNCLEAR_LINKS: &[&str] = &[
    "click here", "click", "here", "link", "this link", "this", "more", "read more", "learn more",
    "more info", "more information", "info", "details", "go", "go here", "see here", "page",
    "website", "web site",
];

/// Picture file extensions, for alt text that is only a file name.
const PICTURE_FILES: &[&str] = &[
    ".png", ".jpg", ".jpeg", ".gif", ".bmp", ".svg", ".webp", ".tif", ".tiff", ".heic", ".mp4",
    ".webm", ".mov",
];

/// The parts of the page as it sends them (see `accessibilityParts` in `web/editor.js`).
/// Markdown the editor keeps as written is read for its pictures and links, at its place.
pub fn page_parts(parts: &Value) -> Vec<Placed> {
    let mut out = Vec::new();
    for item in parts.as_array().into_iter().flatten() {
        let (Some(from), Some(to)) = (item["from"].as_u64(), item["to"].as_u64()) else {
            continue;
        };
        let (from, to) = (from as usize, to as usize);
        let text = |key: &str| item[key].as_str().unwrap_or_default().to_string();
        let part = match item["kind"].as_str().unwrap_or_default() {
            "heading" => Part::Heading {
                level: item["level"].as_u64().unwrap_or(1).clamp(1, 6) as u8,
                text: collapse(&text("text")),
            },
            "picture" => {
                let attributes: Vec<(String, String)> = item["attributes"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|pair| Some((pair[0].as_str()?.into(), pair[1].as_str()?.into())))
                    .collect();
                let get = |key: &str| {
                    let found = attributes.iter().find(|(name, _)| name == key);
                    found.map(|(_, value)| value.clone()).unwrap_or_default()
                };
                Part::Picture {
                    alt: get("alt-text").trim().to_string(),
                    source: get("source"),
                    attributes: Some(attributes),
                }
            }
            "link" => Part::Link {
                text: collapse(&text("text")),
                href: text("href"),
            },
            "table" => Part::Table {
                header: item["header"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|cell| collapse(cell.as_str().unwrap_or_default()))
                    .collect(),
            },
            "raw" => {
                for placed in structure(&text("markdown")) {
                    if matches!(placed.part, Part::Picture { .. } | Part::Link { .. }) {
                        out.push(Placed { from, to, ..placed });
                    }
                }
                continue;
            }
            _ => continue,
        };
        out.push(Placed { part, from, to });
    }
    out
}

/// Whether document properties give the page a title.
pub fn has_title(properties: &Properties) -> bool {
    let Properties::Entries(entries) = properties else {
        return false;
    };
    entries.iter().any(|property| {
        property.key.trim().eq_ignore_ascii_case("title")
            && !property.value.trim().trim_matches(['"', '\'']).trim().is_empty()
    })
}

/// The issues in a page of `parts`, most serious first and then in page order. `has_title`:
/// the page has a title property. `theme`: the text theme it is shown and exported in.
pub fn check(parts: &[Placed], has_title: bool, theme: &Theme) -> Vec<Issue> {
    let mut issues = Vec::new();
    let mut add = |rule, detail: String, placed: Option<&Placed>, fix| {
        issues.push(Issue {
            rule,
            detail,
            place: placed.map(|placed| (placed.from as i32, placed.to as i32)),
            fix,
        });
    };
    let mut last_level = None;
    let mut used_levels = [false; 6];
    let mut has_heading_1 = false;
    for placed in parts {
        match &placed.part {
            Part::Picture {
                alt,
                source,
                attributes,
            } => {
                let kind = if is_video(source) { "Video" } else { "Picture" };
                let detail = format!("{kind}: {}", file_name(source));
                let fix = attributes
                    .as_ref()
                    .map(|attributes| Fix::EditPicture(placed.from as i32, attributes.clone()));
                if alt.is_empty() {
                    add(Rule::MissingAltText, detail, Some(placed), fix);
                } else if is_file_name(alt, source) {
                    add(Rule::FileNameAltText, format!("{detail} (alt text \"{alt}\")"), Some(placed), fix);
                }
            }
            Part::Table { header } => {
                let blank: Vec<usize> = (1..=header.len())
                    .filter(|&column| header[column - 1].trim().is_empty())
                    .collect();
                if blank.len() == header.len() {
                    add(Rule::EmptyTableHeader, "Table".into(), Some(placed), None);
                } else if !blank.is_empty() {
                    let columns: Vec<String> = blank.iter().map(usize::to_string).collect();
                    let detail = match columns.as_slice() {
                        [one] => format!("Table: column {one}"),
                        many => format!("Table: columns {}", many.join(", ")),
                    };
                    add(Rule::MissingColumnHeader, detail, Some(placed), None);
                }
            }
            Part::Heading { level, text } => {
                used_levels[usize::from(*level - 1)] = true;
                has_heading_1 |= *level == 1;
                let name = format!("Heading {level}");
                if text.is_empty() {
                    add(Rule::EmptyHeading, name.clone(), Some(placed), None);
                }
                // Deeper by more than one level than the heading before.
                if let Some(last) = last_level
                    && *level > last + 1
                {
                    let shown = if text.is_empty() { name } else { format!("{name}: {text}") };
                    let detail = format!("{shown} (after Heading {last})");
                    add(Rule::SkippedHeading, detail, Some(placed), None);
                }
                last_level = Some(*level);
            }
            Part::Link { text, href } => {
                let plain = text
                    .trim_matches(|c: char| c.is_ascii_punctuation() || c.is_whitespace())
                    .to_lowercase();
                if UNCLEAR_LINKS.contains(&plain.as_str()) {
                    add(Rule::UnclearLink, format!("\"{text}\""), Some(placed), None);
                } else if is_address(text) {
                    add(Rule::AddressAsLinkText, text.clone(), Some(placed), None);
                } else if text.is_empty() && !href.is_empty() {
                    add(Rule::UnclearLink, format!("A link with no text, to {href}"), Some(placed), None);
                }
            }
        }
    }

    // The theme's colors, for the text the page has, on the white of SharePoint and exports.
    for (index, style) in theme.styles.iter().enumerate() {
        if index != PARAGRAPH && !used_levels[index] {
            continue;
        }
        let ratio = contrast(style.color, [255, 255, 255]);
        let large = style.size >= 24.0 || (style.size >= 18.66 && style.weight >= 700);
        let needed = if large { 3.0 } else { 4.5 };
        if ratio < needed {
            let detail = format!(
                "{} text in \"{}\" ({} on white): {:.1}:1, where {needed}:1 is needed",
                PARTS[index].1,
                theme.name,
                style.color_text(),
                // Rounded down, so it never reads as enough.
                (ratio * 10.0).floor() / 10.0,
            );
            add(Rule::LowContrast, detail, None, Some(Fix::ThemeManager));
        }
    }

    if !has_title && !has_heading_1 {
        add(Rule::NoTitle, "The page".into(), None, Some(Fix::Properties));
    }

    issues.sort_by_key(|issue| (issue.rule.severity(), issue.place.is_none(), issue.place.map(|p| p.0)));
    issues
}

/// The last part of an address, as a name for it.
fn file_name(source: &str) -> String {
    let path = source.split(['?', '#']).next().unwrap_or_default().trim_end_matches('/');
    let name = path.rsplit(['/', '\\']).next().unwrap_or_default();
    if name.is_empty() { "(no address)".into() } else { name.to_string() }
}

fn is_file_name(alt: &str, source: &str) -> bool {
    let lower = alt.trim().to_lowercase();
    !lower.contains(' ') && PICTURE_FILES.iter().any(|end| lower.ends_with(end))
        || lower == file_name(source).to_lowercase()
}

/// Text that is a whole web address, such as `https://contoso.com/a`.
fn is_address(text: &str) -> bool {
    let lower = text.trim().to_lowercase();
    !lower.contains(' ')
        && (lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("www."))
}

fn collapse(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The WCAG 2.1 contrast ratio of two colors, from 1 to 21.
pub fn contrast(one: [u8; 3], other: [u8; 3]) -> f64 {
    let luminance = |[r, g, b]: [u8; 3]| {
        let channel = |value: u8| {
            let value = f64::from(value) / 255.0;
            if value <= 0.04045 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel(r) + 0.7152 * channel(g) + 0.0722 * channel(b)
    };
    let (a, b) = (luminance(one), luminance(other));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn placed(part: Part, from: usize) -> Placed {
        Placed { part, from, to: from + 1 }
    }

    fn heading(level: u8, text: &str, from: usize) -> Placed {
        placed(Part::Heading { level, text: text.into() }, from)
    }

    fn rules(issues: &[Issue]) -> Vec<Rule> {
        issues.iter().map(|issue| issue.rule).collect()
    }

    #[test]
    fn contrast_is_as_wcag_measures_it() {
        assert!((contrast([0, 0, 0], [255, 255, 255]) - 21.0).abs() < 0.01);
        assert!((contrast([0x76, 0x76, 0x76], [255, 255, 255]) - 4.54).abs() < 0.01);
        assert_eq!(contrast([9, 9, 9], [9, 9, 9]), 1.0);
    }

    #[test]
    fn a_good_page_has_no_issues() {
        let parts = [
            heading(1, "Title", 0),
            heading(2, "Part", 5),
            heading(3, "Detail", 9),
            heading(2, "Next", 14),
            placed(Part::Link { text: "linkedin.com/in/someone".into(), href: "https://x".into() }, 20),
            placed(Part::Picture { alt: "A diagram".into(), source: "a.png".into(), attributes: None }, 30),
            placed(Part::Table { header: vec!["A".into(), "B".into()] }, 40),
            placed(Part::Table { header: vec!["A".into(), "B".into(), "C".into()] }, 45),
        ];
        assert_eq!(check(&parts, false, &Theme::sharepoint()), []);
    }

    #[test]
    fn headings_are_checked() {
        let parts = [heading(2, "A", 0), heading(4, "B", 5), heading(2, "", 9)];
        let issues = check(&parts, true, &Theme::sharepoint());
        assert_eq!(rules(&issues), [Rule::SkippedHeading, Rule::EmptyHeading]);
        assert_eq!(issues[0].detail, "Heading 4: B (after Heading 2)");
        assert_eq!(issues[0].place, Some((5, 6)));
        // No Heading 1 and no title property.
        let issues = check(&parts, false, &Theme::sharepoint());
        assert_eq!(issues.last().unwrap().rule, Rule::NoTitle);
        assert_eq!(issues.last().unwrap().fix, Some(Fix::Properties));
    }

    #[test]
    fn pictures_links_and_tables_are_checked() {
        let attributes = vec![("source".to_string(), "https://x/y/photo.JPG?w=1".to_string())];
        let parts = [
            heading(1, "T", 0),
            placed(Part::Link { text: "Click here!".into(), href: "a".into() }, 2),
            placed(Part::Link { text: "https://contoso.com/a".into(), href: "https://contoso.com/a".into() }, 4),
            placed(Part::Picture { alt: String::new(), source: "https://x/y/photo.JPG?w=1".into(), attributes: Some(attributes.clone()) }, 6),
            placed(Part::Picture { alt: "IMG_0042.png".into(), source: "b.png".into(), attributes: None }, 8),
            placed(Part::Picture { alt: String::new(), source: "https://youtu.be/x".into(), attributes: None }, 9),
            placed(Part::Table { header: vec![" ".into(), String::new()] }, 10),
        ];
        let issues = check(&parts, true, &Theme::sharepoint());
        assert_eq!(
            rules(&issues),
            [Rule::MissingAltText, Rule::MissingAltText, Rule::EmptyTableHeader, Rule::UnclearLink, Rule::FileNameAltText, Rule::AddressAsLinkText]
        );
        assert_eq!(issues[0].detail, "Picture: photo.JPG");
        assert_eq!(issues[0].fix, Some(Fix::EditPicture(6, attributes)));
        assert_eq!(issues[1].detail, "Video: x");
        assert_eq!(issues[3].detail, "\"Click here!\"");
    }

    #[test]
    fn each_table_column_needs_a_header() {
        let table = |header: &[&str]| {
            let header = header.iter().map(|cell| cell.to_string()).collect();
            placed(Part::Table { header }, 3)
        };
        let check_one = |header: &[&str]| {
            check(&[heading(1, "T", 0), table(header)], true, &Theme::sharepoint())
        };
        let issues = check_one(&["Item", " ", "When"]);
        assert_eq!(rules(&issues), [Rule::MissingColumnHeader]);
        assert_eq!(issues[0].detail, "Table: column 2");
        assert_eq!(issues[0].rule.severity(), Severity::Warning);
        assert_eq!(check_one(&["", "B", ""])[0].detail, "Table: columns 1, 3");
        assert_eq!(rules(&check_one(&["", ""])), [Rule::EmptyTableHeader]);
        assert_eq!(check_one(&["A", "B"]), []);
    }

    #[test]
    fn theme_colors_are_checked_for_the_text_the_page_has() {
        let mut theme = Theme::sharepoint();
        // Too light for paragraphs; enough for a large Heading 1; Heading 3 is not used.
        theme.styles[PARAGRAPH].color = [0x99, 0x99, 0x99];
        theme.styles[0].color = [0x80, 0x80, 0x80];
        theme.styles[2].color = [0xee, 0xee, 0xee];
        let issues = check(&[heading(1, "T", 0)], true, &theme);
        assert_eq!(rules(&issues), [Rule::LowContrast]);
        assert!(issues[0].detail.starts_with("Paragraph text in"), "{}", issues[0].detail);
        assert!(issues[0].detail.ends_with("(#999999 on white): 2.8:1, where 4.5:1 is needed"));
        assert_eq!(issues[0].fix, Some(Fix::ThemeManager));
    }

    #[test]
    fn the_sample_shows_every_alert_about_the_page() {
        let source = include_str!("../samples/accessibility-issues.md");
        let about = crate::markdown::about(source);
        let issues = check(&structure(source), about.title.is_some(), &Theme::sharepoint());
        assert_eq!(
            rules(&issues),
            [
                Rule::MissingAltText,
                Rule::MissingAltText,
                Rule::EmptyTableHeader,
                Rule::UnclearLink,
                Rule::FileNameAltText,
                Rule::SkippedHeading,
                Rule::EmptyHeading,
                Rule::MissingColumnHeader,
                Rule::AddressAsLinkText,
                Rule::NoTitle,
            ]
        );
    }

    #[test]
    fn the_page_sends_its_parts() {
        let parts = page_parts(&json!([
            { "kind": "heading", "level": 2, "text": " A  b ", "from": 0, "to": 5 },
            { "kind": "picture", "attributes": [["source", "p.png"], ["alt-text", " "]], "from": 5, "to": 6 },
            { "kind": "link", "text": "here", "href": "x", "from": 7, "to": 11 },
            { "kind": "table", "header": ["A"], "from": 12, "to": 30 },
            { "kind": "raw", "markdown": "![](q.png) and <b>", "from": 31, "to": 32 },
            { "kind": "heading", "level": 2 },
        ]));
        assert_eq!(parts.len(), 5);
        assert_eq!(parts[0].part, Part::Heading { level: 2, text: "A b".into() });
        assert!(matches!(&parts[1].part, Part::Picture { alt, attributes: Some(_), .. } if alt.is_empty()));
        assert!(matches!(&parts[4].part, Part::Picture { source, .. } if source == "q.png"));
        assert_eq!((parts[4].from, parts[4].to), (31, 32));
    }
}
