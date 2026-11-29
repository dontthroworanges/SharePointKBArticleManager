//! Changing the style of headings in Markdown text as it is typed (the Markdown view), leaving
//! everything else in it alone.

use super::parse::options;
use comrak::nodes::NodeValue;
use comrak::{Arena, parse_document};

/// Gives the headings of `source` at `chosen` (by index, in order) `level`, or with `None` makes
/// them paragraphs. `None` if that cannot be done without changing anything else on the page.
pub fn restyle_headings(source: &str, chosen: &[usize], level: Option<u8>) -> Option<String> {
    let source = source.replace("\r\n", "\n");
    let mut heading = 0;
    let expected: Vec<(String, String)> = blocks(&source)
        .into_iter()
        .filter_map(|(kind, text)| {
            if !kind.starts_with("heading") {
                return Some((kind, text));
            }
            let is_chosen = chosen.contains(&heading);
            heading += 1;
            match level {
                _ if !is_chosen => Some((kind, text)),
                Some(level) => Some((format!("heading{level}"), text)),
                // Nothing is left of an empty heading.
                None if text.is_empty() => None,
                None => Some(("paragraph".into(), text)),
            }
        })
        .collect();
    // A paragraph may need blank lines to keep it apart from the text around it.
    [false, true]
        .into_iter()
        .filter_map(|apart| rewrite(&source, chosen, level, apart))
        .find(|changed| blocks(changed) == expected)
}

/// The blocks of Markdown `source` in order: what each is, and its text.
fn blocks(source: &str) -> Vec<(String, String)> {
    let arena = Arena::new();
    let root = parse_document(&arena, source, &options());
    root.descendants()
        .filter(|node| node.data().value.block())
        .map(|node| {
            let data = node.data();
            let kind = match &data.value {
                NodeValue::Heading(heading) => format!("heading{}", heading.level),
                value => value.xml_node_name().to_string(),
            };
            let mut text = match &data.value {
                NodeValue::CodeBlock(code) => code.literal.clone(),
                NodeValue::HtmlBlock(html) => html.literal.clone(),
                _ => String::new(),
            };
            for part in node.descendants().skip(1) {
                let part = part.data();
                match &part.value {
                    value if value.block() => {}
                    NodeValue::Text(literal) => text.push_str(literal),
                    NodeValue::Code(code) => text.push_str(&code.literal),
                    NodeValue::SoftBreak | NodeValue::LineBreak => text.push(' '),
                    value => text.push_str(&format!("<{}>", value.xml_node_name())),
                }
            }
            (kind, text.trim().to_string())
        })
        .collect()
}

/// Rewrites the chosen headings' lines; with `apart`, with blank lines around new paragraphs.
fn rewrite(source: &str, chosen: &[usize], level: Option<u8>, apart: bool) -> Option<String> {
    let mut lines: Vec<Option<String>> = source
        .split('\n')
        .map(|line| Some(line.to_string()))
        .collect();
    // Lines to have a blank line before them, and what that line starts with (a quote goes on
    // through it).
    let mut blank_before: Vec<(usize, String)> = Vec::new();
    let arena = Arena::new();
    let root = parse_document(&arena, source, &options());
    let mut index = 0;
    for node in root.descendants() {
        let data = node.data();
        let NodeValue::Heading(heading) = &data.value else {
            continue;
        };
        let is_chosen = chosen.contains(&index);
        index += 1;
        if !is_chosen || level == Some(heading.level) {
            continue;
        }
        let position = data.sourcepos;
        let first = position.start.line.checked_sub(1)?;
        let last = if heading.setext {
            position.end.line.checked_sub(1)?
        } else {
            first
        };
        let column = position.start.column.checked_sub(1)?;
        let before = lines.get(first)?.as_ref()?.get(..column)?.to_string();
        match level {
            Some(level) if heading.setext => underlined(&mut lines, first, last, column, level)?,
            Some(level) => numbered(lines.get_mut(first)?.as_mut()?, column, level)?,
            None => {
                if heading.setext {
                    (last > first).then_some(())?;
                    *lines.get_mut(last)? = None;
                } else {
                    unmarked(lines[first].as_mut()?, column, heading.closed)?;
                }
                if apart {
                    let quote = if before.contains('>') {
                        before.trim_end().to_string()
                    } else {
                        String::new()
                    };
                    blank_before.push((first, quote.clone()));
                    blank_before.push((last + 1, quote));
                }
            }
        }
    }
    let is_blank = |line: &str| line.trim_matches([' ', '\t', '>']).is_empty();
    let mut changed: Vec<String> = Vec::new();
    for (number, line) in lines.into_iter().enumerate() {
        let wanted = blank_before.iter().find(|(at, _)| *at == number);
        if let Some((_, quote)) = wanted
            && line.as_deref().is_some_and(|line| !is_blank(line))
            && changed.last().is_some_and(|line| !is_blank(line))
        {
            changed.push(quote.clone());
        }
        changed.extend(line);
    }
    Some(changed.join("\n"))
}

/// `## Heading`, starting at the byte `column`, as a paragraph's text.
fn unmarked(line: &mut String, column: usize, closed: bool) -> Option<()> {
    numbered(line, column, 1)?;
    let (before, rest) = line.split_at(column);
    let mut text = rest.trim_start().strip_prefix('#')?.trim();
    if closed {
        text = text.trim_end_matches('#').trim_end();
    }
    *line = format!("{before}{}", escaped(text));
    Some(())
}

/// `text` with a backslash if, at the start of a line, it would be a list, a quote, a heading or
/// a rule.
fn escaped(text: &str) -> String {
    let digits = text.bytes().take_while(u8::is_ascii_digit).count();
    let mut rest = text[digits..].chars();
    let mark = rest.next();
    let alone = rest.next().is_none_or(char::is_whitespace);
    let rule = text.trim_matches(['-', '*', '_', ' ']).is_empty();
    let at = match mark {
        Some('.' | ')') if digits > 0 && alone => digits,
        Some('-' | '+' | '*') if digits == 0 && alone => 0,
        Some('>' | '#') if digits == 0 => 0,
        Some('-' | '*' | '_') if digits == 0 && rule => 0,
        _ => return text.to_string(),
    };
    format!("{}\\{}", &text[..at], &text[at..])
}

/// `## Heading`, starting at the byte `column` (a quote or list may come before it).
fn numbered(line: &mut String, column: usize, level: u8) -> Option<()> {
    let rest = line.get(column..)?;
    let start = column + (rest.len() - rest.trim_start_matches(' ').len());
    let marks = line[start..].bytes().take_while(|&byte| byte == b'#').count();
    if marks == 0 {
        return None;
    }
    line.replace_range(start..start + marks, &"#".repeat(usize::from(level)));
    Some(())
}

/// A heading underlined with `=` or `-`: only levels 1 and 2 have an underline, so the others
/// become `### Heading`.
fn underlined(
    lines: &mut [Option<String>],
    first: usize,
    last: usize,
    column: usize,
    level: u8,
) -> Option<()> {
    if last <= first {
        return None;
    }
    let underline = lines.get_mut(last)?.as_mut()?;
    if !underline.trim_end().ends_with(['=', '-']) {
        return None;
    }
    if level <= 2 {
        let mark = if level == 1 { "=" } else { "-" };
        let end = underline.trim_end().len();
        let start = underline[..end].trim_end_matches(['=', '-']).len();
        underline.replace_range(start..end, &mark.repeat(end - start));
        return Some(());
    }
    let mut text = lines[first].as_ref()?.trim_end().to_string();
    text.get(column..)?;
    text.insert_str(column, &format!("{} ", "#".repeat(usize::from(level))));
    // A heading of this kind is one line.
    for line in &mut lines[first + 1..last] {
        let more = line.take()?;
        text.push(' ');
        text.push_str(more.trim_start_matches([' ', '\t', '>']).trim_end());
    }
    lines[first] = Some(text);
    lines[last] = None;
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn restyled(source: &str, chosen: &[usize], level: u8) -> String {
        restyle_headings(source, chosen, Some(level)).expect("can be changed")
    }

    fn paragraph(source: &str, chosen: &[usize]) -> String {
        restyle_headings(source, chosen, None).expect("can be changed")
    }

    #[test]
    fn several_headings_take_a_new_level() {
        assert_eq!(
            restyled(
                "---\ntitle: x\n---\n\n# One\n\n```\n# code\n```\n\n## Two ##\n\n### Three\n",
                &[1, 2],
                4
            ),
            "---\ntitle: x\n---\n\n# One\n\n```\n# code\n```\n\n#### Two ##\n\n#### Three\n"
        );
    }

    #[test]
    fn headings_in_quotes_and_lists_keep_what_is_before_them() {
        assert_eq!(restyled("> # Quoted é\n", &[0], 3), "> ### Quoted é\n");
        assert_eq!(restyled("- # Item\n", &[0], 2), "- ## Item\n");
        assert_eq!(restyled("  # Indented\n", &[0], 2), "  ## Indented\n");
    }

    #[test]
    fn underlined_headings() {
        assert_eq!(restyled("One\n===\n\ntext\n", &[0], 2), "One\n---\n\ntext\n");
        assert_eq!(restyled("One\n---\ntext\n", &[0], 1), "One\n===\ntext\n");
        assert_eq!(restyled("One\n===\ntext\n", &[0], 3), "### One\ntext\n");
        assert_eq!(restyled("One\nmore\n===\n", &[0], 3), "### One more\n");
        assert_eq!(restyled("> One\n> ---\n", &[0], 5), "> ##### One\n");
    }

    #[test]
    fn what_would_change_the_text_is_left_alone() {
        // The # at the end would be taken as part of the marks.
        assert_eq!(restyle_headings("One #\n===\n", &[0], Some(3)), None);
    }

    #[test]
    fn headings_become_paragraphs() {
        assert_eq!(
            paragraph("# One\n\n## Two ##\n\ntext\n\n## Three\n", &[1, 2]),
            "# One\n\nTwo\n\ntext\n\nThree\n"
        );
        assert_eq!(paragraph("One\n===\n\ntext\n", &[0]), "One\n\ntext\n");
        assert_eq!(paragraph("- # A\n- # B\n", &[0, 1]), "- A\n- B\n");
        assert_eq!(paragraph("# A\n\n##\n\ntext\n", &[1]), "# A\n\n\n\ntext\n");
    }

    #[test]
    fn a_new_paragraph_stays_apart_from_the_text_around_it() {
        assert_eq!(
            paragraph("above\n## Two\nbelow\n", &[0]),
            "above\n\nTwo\n\nbelow\n"
        );
        assert_eq!(paragraph("## A\n## B\n", &[0, 1]), "A\n\nB\n");
        assert_eq!(paragraph("One\n===\ntext\n", &[0]), "One\n\ntext\n");
        assert_eq!(paragraph("> ## Two\n> below\n", &[0]), "> Two\n>\n> below\n");
        assert_eq!(paragraph("## Two\n---\n", &[0]), "Two\n\n---\n");
    }

    #[test]
    fn a_new_paragraph_is_not_taken_for_something_else() {
        assert_eq!(paragraph("## 1. Intro\n", &[0]), "1\\. Intro\n");
        assert_eq!(paragraph("## - dash\n", &[0]), "\\- dash\n");
        assert_eq!(paragraph("## > quote\n", &[0]), "\\> quote\n");
        assert_eq!(paragraph("## **Bold** text\n", &[0]), "**Bold** text\n");
        assert_eq!(paragraph("## 2024 plan\n", &[0]), "2024 plan\n");
    }
}
