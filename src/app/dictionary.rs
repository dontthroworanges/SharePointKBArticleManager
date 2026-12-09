//! The document's own dictionary: the words its author chose to ignore when checking spelling,
//! kept with the document in the `KBArticleManagerDictionary` property of its front matter, on one line and
//! separated by semicolons:
//!
//! ```yaml
//! KBArticleManagerDictionary: Contoso; Fabrikam; intranet
//! ```

use crate::markdown::{Properties, Property};
use std::ops::Range;

/// The property's name. Any case is read.
pub const KEY: &str = "KBArticleManagerDictionary";

pub fn is_key(key: &str) -> bool {
    key.trim().eq_ignore_ascii_case(KEY)
}

/// The words in the document's dictionary.
pub fn terms(properties: &Properties) -> Vec<String> {
    match properties {
        Properties::None => Vec::new(),
        Properties::Entries(entries) => entries
            .iter()
            .filter(|entry| is_key(&entry.key))
            .flat_map(|entry| read_value(&entry.value))
            .collect(),
        Properties::Raw(yaml) => yaml_terms(&lines(yaml)),
    }
}

/// Adds a word to the document's dictionary; whether it was not there yet.
pub fn add(properties: &mut Properties, word: &str) -> bool {
    let mut words = terms(properties);
    let new = push(&mut words, word);
    if new {
        set(properties, &words);
    }
    new
}

/// Makes the document's dictionary hold `words`. Without any, the property goes.
pub fn set(properties: &mut Properties, words: &[String]) {
    if words.is_empty() {
        match properties {
            Properties::None => {}
            Properties::Entries(entries) => {
                entries.retain(|entry| !is_key(&entry.key));
                if entries.is_empty() {
                    *properties = Properties::None;
                }
            }
            Properties::Raw(yaml) => *yaml = without(yaml),
        }
        return;
    }
    let value = write_value(words);
    match properties {
        Properties::Raw(yaml) => *yaml = with_terms(yaml, words),
        Properties::Entries(entries) => {
            // All in one, should there be several.
            let first = entries.iter().position(|entry| is_key(&entry.key));
            let mut index = 0;
            entries.retain(|entry| {
                index += 1;
                !is_key(&entry.key) || Some(index - 1) == first
            });
            match first {
                Some(first) => entries[first].value = value,
                None => entries.push(Property {
                    key: KEY.into(),
                    value,
                }),
            }
        }
        Properties::None => {
            *properties = Properties::Entries(vec![Property {
                key: KEY.into(),
                value,
            }]);
        }
    }
}

/// The words typed in the Edit Dictionary dialog: one to a line, or separated by semicolons.
pub fn typed(text: &str) -> Vec<String> {
    let mut words = Vec::new();
    for word in text.split(['\r', '\n', ';']) {
        push(&mut words, word);
    }
    words
}

/// The words in the dictionary of a page as Markdown.
pub fn source_terms(markdown: &str) -> Vec<String> {
    let all: Vec<&str> = markdown.split('\n').collect();
    front_matter(&all).map_or_else(Vec::new, |inside| yaml_terms(&all[inside]))
}

/// A page's Markdown with `words` added to its dictionary.
pub fn add_to_source<'a>(markdown: &str, words: impl IntoIterator<Item = &'a str>) -> String {
    let mut known = source_terms(markdown);
    let mut changed = false;
    for word in words {
        changed |= push(&mut known, word);
    }
    if changed {
        set_in_source(markdown, &known)
    } else {
        markdown.to_string()
    }
}

/// A page's Markdown with its dictionary holding `words`. Without any, the property goes.
pub fn set_in_source(markdown: &str, words: &[String]) -> String {
    let all: Vec<&str> = markdown.split('\n').collect();
    let Some(inside) = front_matter(&all) else {
        return if words.is_empty() {
            markdown.to_string()
        } else {
            format!("---\n{KEY}: {}\n---\n\n{markdown}", write_value(words))
        };
    };
    let before = all[inside.clone()].join("\n");
    let yaml = if words.is_empty() {
        without(&before)
    } else {
        with_terms(&before, words)
    };
    if yaml == before {
        return markdown.to_string();
    }
    let mut output = all[..inside.start].to_vec();
    if yaml.is_empty() {
        // Nothing is left between the lines, so they go too.
        let after = &all[inside.end + 1..];
        let blank = after.first().is_some_and(|line| line.trim().is_empty());
        return after[usize::from(blank)..].join("\n");
    }
    output.push(&yaml);
    output.extend(&all[inside.end..]);
    output.join("\n")
}

/// YAML without its dictionary, for the Document Properties page, where that is on its own.
pub fn without(yaml: &str) -> String {
    without_key(yaml, is_key)
}

/// `edited`, which came from [`without`], with the dictionary of `yaml` put back.
pub fn put_back(edited: &str, yaml: &str) -> String {
    put_back_key(edited, yaml, is_key)
}

/// YAML without the property `is` names (and the indented lines that belong to it).
pub fn without_key(yaml: &str, is: fn(&str) -> bool) -> String {
    let mut all = lines(yaml);
    if let Some(range) = locate_key(&all, is) {
        all.drain(range);
    }
    all.join(separator(yaml))
}

/// `edited`, which came from [`without_key`], with the property `is` names in `yaml` put back.
pub fn put_back_key(edited: &str, yaml: &str, is: fn(&str) -> bool) -> String {
    let all = lines(yaml);
    let Some(range) = locate_key(&all, is) else {
        return edited.to_string();
    };
    let mut output = lines(edited);
    if edited.is_empty() {
        output.clear();
    }
    // Where it was, as far as there still are lines before it. It must not come between a
    // property and the indented lines that belong to it.
    let mut at = range.start.min(output.len());
    while output.get(at).is_some_and(|line| continues(line)) {
        at += 1;
    }
    output.splice(at..at, all[range].iter().copied());
    // The text box's line ends, if it has any.
    let ends = if output.len() > 1 && !edited.contains(['\r', '\n']) {
        separator(yaml)
    } else {
        separator(edited)
    };
    output.join(ends)
}

fn push(words: &mut Vec<String>, word: &str) -> bool {
    let word = word.trim();
    let new = !word.is_empty() && !words.iter().any(|known| known == word);
    if new {
        words.push(word.to_string());
    }
    new
}

/// The lines between the `---` lines at the top of a page.
fn front_matter(lines: &[&str]) -> Option<Range<usize>> {
    let delimiter = |line: &&str| line.trim_end() == "---";
    if !lines.first().is_some_and(&delimiter) {
        return None;
    }
    let close = lines.iter().skip(1).position(&delimiter)? + 1;
    Some(1..close)
}

/// How the lines of `yaml` end: a text box separates its lines with carriage returns.
pub fn separator(yaml: &str) -> &'static str {
    if yaml.contains("\r\n") {
        "\r\n"
    } else if yaml.contains('\r') && !yaml.contains('\n') {
        "\r"
    } else {
        "\n"
    }
}

pub fn lines(yaml: &str) -> Vec<&str> {
    yaml.split(separator(yaml)).collect()
}

/// A line that belongs to the property above it.
fn continues(line: &str) -> bool {
    line.starts_with([' ', '\t']) || line.starts_with("- ") || line == "-"
}

/// The lines the dictionary takes up.
fn locate(lines: &[&str]) -> Option<Range<usize>> {
    locate_key(lines, is_key)
}

/// The lines the property `is` names takes up.
pub fn locate_key(lines: &[&str], is: fn(&str) -> bool) -> Option<Range<usize>> {
    let start = lines.iter().position(|line| {
        !line.starts_with([' ', '\t'])
            && line.split_once(':').is_some_and(|(key, value)| {
                is(key) && (value.trim_end().is_empty() || value.starts_with([' ', '\t']))
            })
    })?;
    let more = lines[start + 1..]
        .iter()
        .take_while(|line| continues(line))
        .count();
    Some(start..start + 1 + more)
}

fn yaml_terms(lines: &[&str]) -> Vec<String> {
    let Some(range) = locate(lines) else {
        return Vec::new();
    };
    let first = lines[range.start]
        .split_once(':')
        .map_or("", |(_, value)| value)
        .trim();
    // Over several lines, as someone may have written it: a block of text, or a list.
    let mut value = if first.starts_with(['|', '>']) {
        String::new()
    } else {
        first.to_string()
    };
    for line in &lines[range.start + 1..range.end] {
        match line.trim().strip_prefix('-') {
            Some(item) => {
                value.push(';');
                value.push_str(item);
            }
            None => {
                value.push(' ');
                value.push_str(line.trim());
            }
        }
    }
    read_value(&value)
}

/// `yaml` with its dictionary holding `words`.
fn with_terms(yaml: &str, words: &[String]) -> String {
    let line = format!("{KEY}: {}", write_value(words));
    let mut all = lines(yaml);
    match locate(&all) {
        Some(range) => {
            all.splice(range, [line.as_str()]);
        }
        None => {
            while all.last().is_some_and(|last| last.trim().is_empty()) {
                all.pop();
            }
            all.push(&line);
        }
    }
    all.join(separator(yaml))
}

/// The words in a YAML scalar.
fn read_value(value: &str) -> Vec<String> {
    let mut words = Vec::new();
    for word in read_scalar(value).split(';') {
        push(&mut words, word);
    }
    words
}

/// The text of a YAML scalar on one line: without its quotes, or its comment.
pub fn read_scalar(value: &str) -> String {
    let value = value.trim();
    let quoted = |quote: char| {
        (value.len() >= 2)
            .then_some(value)?
            .strip_prefix(quote)?
            .strip_suffix(quote)
    };
    if let Some(inner) = quoted('"') {
        inner.replace("\\\"", "\"").replace("\\\\", "\\")
    } else if let Some(inner) = quoted('\'') {
        inner.replace("''", "'")
    } else {
        // The rest is a comment.
        value.split(" #").next().unwrap_or_default().trim().to_string()
    }
}

/// A YAML scalar holding `words`, in quotes only where YAML would read it as something else.
fn write_value(words: &[String]) -> String {
    write_scalar(&words.join("; "))
}

/// A YAML scalar holding `text`, in quotes only where YAML would read it as something else.
pub fn write_scalar(text: &str) -> String {
    let reserved = ["true", "false", "yes", "no", "on", "off", "null"];
    let plain = text.starts_with(char::is_alphabetic)
        && !text.contains(": ")
        && !text.contains(" #")
        && !text.ends_with(':')
        && !reserved.contains(&text.to_ascii_lowercase().as_str());
    if plain || text.is_empty() {
        text.to_string()
    } else {
        format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::markdown::{parse, serialize};

    #[test]
    fn ignored_words_are_saved_on_one_line_and_read_back() {
        let mut page = parse("---\ntitle: Page\n---\n\nText\n");
        assert!(add(&mut page.properties, "Contoso"));
        assert!(add(&mut page.properties, "Fabrikam"));
        assert!(!add(&mut page.properties, "Contoso"));
        let saved = serialize(&page);
        assert_eq!(
            saved,
            "---\ntitle: Page\nKBArticleManagerDictionary: Contoso; Fabrikam\n---\n\nText\n"
        );
        assert_eq!(terms(&parse(&saved).properties), ["Contoso", "Fabrikam"]);
    }

    #[test]
    fn a_page_without_properties_gets_them() {
        let mut page = parse("Text\n");
        add(&mut page.properties, "Contoso");
        assert_eq!(serialize(&page), "---\nKBArticleManagerDictionary: Contoso\n---\n\nText\n");
        let source = add_to_source("Text\n", ["Contoso"]);
        assert_eq!(source, "---\nKBArticleManagerDictionary: Contoso\n---\n\nText\n");
    }

    #[test]
    fn values_yaml_would_misread_are_quoted() {
        for word in ["'tis", "null", "2nd", "\u{2019}twas"] {
            let mut properties = Properties::None;
            add(&mut properties, word);
            let Properties::Entries(entries) = &properties else {
                panic!("simple properties");
            };
            assert!(entries[0].value.starts_with('"'), "{}", entries[0].value);
            assert_eq!(terms(&properties), [word]);
        }
    }

    #[test]
    fn the_markdown_changes_only_in_its_dictionary() {
        let source = "---\ntags:\n  - a\nkbarticlemanagerdictionary: Contoso\nlast: 1\n---\n\n# A\n\n---\n";
        assert_eq!(
            add_to_source(source, ["Contoso", "Fabrikam"]),
            "---\ntags:\n  - a\nKBArticleManagerDictionary: Contoso; Fabrikam\nlast: 1\n---\n\n# A\n\n---\n"
        );
        assert_eq!(add_to_source(source, ["Contoso"]), source);
        assert_eq!(
            add_to_source("---\n---\nText", ["Contoso"]),
            "---\nKBArticleManagerDictionary: Contoso\n---\nText"
        );
    }

    #[test]
    fn an_edited_dictionary_replaces_the_one_before() {
        let words = typed("Contoso\r Fabrikam ; intranet\n\nContoso");
        assert_eq!(words, ["Contoso", "Fabrikam", "intranet"]);
        let mut page = parse("---\nkbarticlemanagerdictionary: a\ntitle: Page\nKBArticleManagerDictionary: b\n---\n\nText\n");
        set(&mut page.properties, &words);
        assert_eq!(
            serialize(&page),
            "---\nkbarticlemanagerdictionary: Contoso; Fabrikam; intranet\ntitle: Page\n---\n\nText\n"
        );
        set(&mut page.properties, &[]);
        assert_eq!(serialize(&page), "---\ntitle: Page\n---\n\nText\n");
        assert_eq!(
            set_in_source("---\nKBArticleManagerDictionary: a\ntitle: Page\n---\n\nText\n", &[]),
            "---\ntitle: Page\n---\n\nText\n"
        );
        assert_eq!(set_in_source("---\nKBArticleManagerDictionary: a\n---\n\nText\n", &[]), "Text\n");
        assert_eq!(set_in_source("Text\n", &[]), "Text\n");
        assert_eq!(set_in_source("---\n---\nText", &[]), "---\n---\nText");
        let mut only = parse("---\nKBArticleManagerDictionary: a\n---\n\nText\n");
        set(&mut only.properties, &[]);
        assert_eq!(only.properties, Properties::None);
    }

    #[test]
    fn complex_yaml_keeps_everything_else() {
        let yaml = "tags:\n  - a\nKBArticleManagerDictionary:\n  - Contoso\n  - Fabrikam\nlast: 1";
        let mut properties = Properties::Raw(yaml.into());
        assert_eq!(terms(&properties), ["Contoso", "Fabrikam"]);
        add(&mut properties, "intranet");
        assert_eq!(
            properties,
            Properties::Raw("tags:\n  - a\nKBArticleManagerDictionary: Contoso; Fabrikam; intranet\nlast: 1".into())
        );
    }

    #[test]
    fn a_hidden_dictionary_survives_edits_to_the_rest() {
        let yaml = "tags:\n  - a\nKBArticleManagerDictionary: Contoso\nlast: 1";
        let shown = without(yaml);
        assert_eq!(shown, "tags:\n  - a\nlast: 1");
        assert_eq!(put_back(&shown, yaml), yaml);
        assert_eq!(put_back("", yaml), "KBArticleManagerDictionary: Contoso");
        assert_eq!(
            put_back("tags:\n  - a\n  - b\nlast: 2", yaml),
            "tags:\n  - a\n  - b\nKBArticleManagerDictionary: Contoso\nlast: 2"
        );
        // As a text box has it.
        assert_eq!(
            put_back("tags:\r  - b\rlast: 2", yaml),
            "tags:\r  - b\rKBArticleManagerDictionary: Contoso\rlast: 2"
        );
    }
}
