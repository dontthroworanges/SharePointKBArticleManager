//! Makes a PDF printed by WebView2 meet PDF/UA-1, as far as the printer leaves it short.
//!
//! Chromium tags the PDF (see `app::pdf`), but with some structure types of PDF 2.0, such as
//! Strong and Em, in a file that says it is PDF 1.4. PDF/UA-1 is built on PDF 1.7, where those
//! types are not standard, so each must be mapped to one that is (a role map). The file also has
//! no XMP metadata, which PDF/UA-1 asks for, with the document's title and a PDF/UA identifier,
//! and its links have no description (Contents) for assistive technology.
//!
//! The changes are an incremental update: new versions of the catalog, the structure tree's
//! root and the links, and the metadata, are added to the end of the file, and the rest is left
//! as it was.

use std::collections::{BTreeMap, BTreeSet, HashMap};

/// The standard structure types of PDF 1.7 (ISO 32000-1, 14.8.4).
const STANDARD: &[&str] = &[
    "Document", "Part", "Art", "Sect", "Div", "BlockQuote", "Caption", "TOC", "TOCI", "Index",
    "NonStruct", "Private", "P", "H", "H1", "H2", "H3", "H4", "H5", "H6", "L", "LI", "Lbl",
    "LBody", "Table", "TR", "TH", "TD", "THead", "TBody", "TFoot", "Span", "Quote", "Note",
    "Reference", "BibEntry", "Code", "Link", "Annot", "Ruby", "RB", "RT", "RP", "Warichu", "WT",
    "WP", "Figure", "Formula", "Form",
];

/// The standard type that stands for a type PDF 1.7 does not have.
fn standard_for(kind: &str) -> &'static str {
    match kind {
        "Title" => "P",
        "Aside" | "DocumentFragment" => "Div",
        "FENote" => "Note",
        // Strong, Em, Sub and any other.
        _ => "Span",
    }
}

/// `pdf` with what PDF/UA-1 asks for added; `title` is the document's title, and `links` the
/// text of its links by address (see `link_texts`). A PDF that is not tagged, or already has all
/// of it, is given back as it was.
pub fn finish(pdf: &[u8], title: &str, links: &HashMap<String, String>) -> Result<Vec<u8>, String> {
    let file = File::read(pdf)?;
    // Then the latest table might not have the objects that are changed.
    if contains(&file.trailer, b"/Prev") || contains(&file.trailer, b"/XRefStm") {
        return Err("it has been updated since it was printed".into());
    }
    let catalog = file.object(file.root)?;
    let Some(tree) = reference(catalog, b"/StructTreeRoot") else {
        return Ok(pdf.to_vec());
    };
    let root = file.object(tree)?;
    let role_map = role_map(&structure_types(pdf));
    let add_roles = !contains(root, b"/RoleMap") && !role_map.is_empty();
    let add_metadata = !contains(catalog, b"/Metadata");

    // Each link is described, as PDF/UA-1 asks (Contents).
    let mut changed = BTreeMap::new();
    for &number in file.offsets.keys() {
        let Ok(annotation) = file.object(number) else {
            continue;
        };
        if name_after(annotation, b"/Subtype").as_deref() != Some("Link")
            || find_key(annotation, b"/Contents").is_some()
        {
            continue;
        }
        let description = match literal_after(annotation, b"/URI") {
            // Chromium may add a slash to an address.
            Some(address) => links
                .get(&address)
                .or_else(|| links.get(address.strip_suffix('/')?))
                .cloned()
                .unwrap_or(address),
            None => "A link to another part of this document".to_string(),
        };
        let entry = format!("\n/Contents {}", text_string(&description));
        changed.insert(number, with_entries(annotation, &entry)?);
    }

    let metadata = file.size;
    let (bodies, size) = list_bodies(&file, file.size + u32::from(add_metadata));
    changed.extend(bodies);

    if !add_roles && !add_metadata && changed.is_empty() {
        return Ok(pdf.to_vec());
    }
    if add_roles {
        let entries: String = role_map
            .iter()
            .map(|(kind, standard)| format!("/{kind} /{standard}\n"))
            .collect();
        changed.insert(tree, with_entries(root, &format!("\n/RoleMap <<\n{entries}>>"))?);
    }
    if add_metadata {
        let mut entries = format!("\n/Metadata {metadata} 0 R");
        // PDF/UA-1 is built on PDF 1.7; the header says 1.4, and an update cannot change it.
        if !contains(catalog, b"/Version") {
            entries += "\n/Version /1.7";
        }
        changed.insert(file.root, with_entries(catalog, &entries)?);
        let xmp = xmp(title);
        let mut stream = format!(
            "<</Type /Metadata\n/Subtype /XML\n/Length {}>>\nstream\n",
            xmp.len()
        )
        .into_bytes();
        stream.extend_from_slice(xmp.as_bytes());
        stream.extend_from_slice(b"\nendstream");
        changed.insert(metadata, stream);
    }

    let mut out = pdf.to_vec();
    if !out.ends_with(b"\n") {
        out.push(b'\n');
    }
    let mut offsets = Vec::new();
    for (number, body) in &changed {
        offsets.push((*number, out.len()));
        out.extend_from_slice(format!("{number} 0 obj\n").as_bytes());
        out.extend_from_slice(body);
        out.extend_from_slice(b"\nendobj\n");
    }
    let xref = out.len();
    out.extend_from_slice(b"xref\n");
    for (number, offset) in offsets {
        out.extend_from_slice(format!("{number} 1\n{offset:010} 00000 n \n").as_bytes());
    }
    let mut trailer = format!("trailer\n<</Size {size}\n/Root {} 0 R\n", file.root);
    if let Some(info) = reference(&file.trailer, b"/Info") {
        trailer += &format!("/Info {info} 0 R\n");
    }
    if let Some(id) = array(&file.trailer, b"/ID") {
        trailer += &format!("/ID {}\n", String::from_utf8_lossy(id));
    }
    trailer += &format!("/Prev {}>>\nstartxref\n{xref}\n%%EOF\n", file.xref);
    out.extend_from_slice(trailer.as_bytes());
    Ok(out)
}

/// A list item's content, besides its label, belongs in exactly one LBody (PAC's quality check
/// "formal correctness of LI elements"), but Chromium puts it in the LI itself: `LI [Lbl P]`.
/// Each such LI is given an LBody, numbered from `next`, that holds its other kids: `LI [Lbl
/// LBody [P]]`. Only an LI whose kids are all elements is changed, since content of its own would
/// mean changing the parent tree too. Gives the objects changed and added, and the number after
/// the last one added.
fn list_bodies(file: &File, mut next: u32) -> (BTreeMap<u32, Vec<u8>>, u32) {
    let mut changed = BTreeMap::new();
    let mut numbers: Vec<u32> = file.offsets.keys().copied().collect();
    numbers.sort_unstable();
    let kind = |number: u32| {
        file.object(number)
            .ok()
            .filter(|element| contains(element, b"/Type /StructElem"))
            .and_then(|element| name_after(element, b"/S"))
    };
    for item in numbers {
        if kind(item).as_deref() != Some("LI") {
            continue;
        }
        let Ok(element) = file.object(item) else { continue };
        let Some(kids) = kid_references(element) else { continue };
        let kinds: Vec<Option<String>> = kids.iter().map(|&kid| kind(kid)).collect();
        // Already right, or not elements this can read.
        if kinds.iter().any(|kind| kind.as_deref() == Some("LBody") || kind.is_none()) {
            continue;
        }
        let (labels, content): (Vec<(u32, &Option<String>)>, Vec<_>) = kids
            .iter()
            .copied()
            .zip(&kinds)
            .partition(|(_, kind)| kind.as_deref() == Some("Lbl"));
        if content.is_empty() {
            continue;
        }
        let body = next;
        let moved: Option<Vec<(u32, Vec<u8>)>> = content
            .iter()
            .map(|&(kid, _)| Some((kid, with_reference(file.object(kid).ok()?, b"/P", body)?)))
            .collect();
        let refs = |list: &[(u32, &Option<String>)]| {
            list.iter().map(|(kid, _)| format!("{kid} 0 R")).collect::<Vec<_>>().join(" ")
        };
        let item_kids = format!("[{}]", (refs(&labels) + &format!(" {body} 0 R")).trim_start());
        let (Some(moved), Some(new_item)) = (moved, with_kids(element, &item_kids)) else {
            continue;
        };
        changed.extend(moved);
        changed.insert(item, new_item);
        changed.insert(
            body,
            format!(
                "<</Type /StructElem\n/S /LBody\n/P {item} 0 R\n/K [{}]>>",
                refs(&content)
            )
            .into_bytes(),
        );
        next += 1;
    }
    (changed, next)
}

/// The elements a structure element's `/K` names, when it names only elements (`n 0 R`, alone
/// or in an array).
fn kid_references(element: &[u8]) -> Option<Vec<u32>> {
    let at = find_key(element, b"/K")?;
    let value = trim_start(&element[at + 2..]);
    let mut rest = match value.strip_prefix(b"[") {
        Some(inside) => &inside[..find(inside, b"]")?],
        None => &value[..reference_length(value)?],
    };
    let mut kids = Vec::new();
    while !trim_start(rest).is_empty() {
        let length = reference_length(trim_start(rest))?;
        let (kid, _) = number(rest)?;
        kids.push(u32::try_from(kid).ok()?);
        rest = &trim_start(rest)[length..];
    }
    Some(kids)
}

/// The length of the reference, `n g R`, that `text` starts with.
fn reference_length(text: &[u8]) -> Option<usize> {
    let (_, after) = number(text)?;
    let (_, after) = number(after)?;
    let after = trim_start(after);
    if !after.starts_with(b"R") || after.get(1).is_some_and(|&b| !is_delimiter(b)) {
        return None;
    }
    Some(text.len() - after.len() + 1)
}

/// The dictionary with the reference that follows the key `key` changed to object `object`. A
/// key's name can be a value too, as in `/S /P`: the one followed by a reference is the key.
fn with_reference(dictionary: &[u8], key: &[u8], object: u32) -> Option<Vec<u8>> {
    let mut from = 0;
    loop {
        let at = from + find_key(&dictionary[from..], key)?;
        from = at + key.len();
        if let Some(length) = reference_length(&dictionary[from..]) {
            let mut out = dictionary[..from].to_vec();
            out.extend_from_slice(format!(" {object} 0 R").as_bytes());
            out.extend_from_slice(&dictionary[from + length..]);
            return Some(out);
        }
    }
}

/// The structure element with its `/K` changed to `kids`.
fn with_kids(element: &[u8], kids: &str) -> Option<Vec<u8>> {
    let from = find_key(element, b"/K")? + 2;
    let value = trim_start(&element[from..]);
    let length = match value.strip_prefix(b"[") {
        Some(inside) => find(inside, b"]")? + 2,
        None => reference_length(value)?,
    };
    let end = element.len() - value.len() + length;
    let mut out = element[..from].to_vec();
    out.extend_from_slice(format!(" {kids}").as_bytes());
    out.extend_from_slice(&element[end..]);
    Some(out)
}

/// What in a tagged PDF's structure PDF/UA checkers would reject and `finish` cannot mend, for
/// the user: a table, row group or row with content of its own besides its rows or cells, such
/// as lines the table draws (see the table rules in `assets/export.css`).
pub fn problems(pdf: &[u8]) -> Vec<String> {
    let mut tables = 0;
    let mut rest = pdf;
    while let Some(at) = find(rest, b"/Type /StructElem") {
        rest = &rest[at + 17..];
        let object = &rest[..find(rest, b"endobj").unwrap_or(rest.len())];
        let kind = name_after(object, b"/S").unwrap_or_default();
        if ["Table", "THead", "TBody", "TFoot", "TR"].contains(&kind.as_str())
            && has_own_content(object)
        {
            tables += 1;
        }
    }
    if tables == 0 {
        return Vec::new();
    }
    vec![format!(
        "Its tables may not pass PDF/UA and WCAG checks: content outside the cells was found in \
         {tables} {}.",
        if tables == 1 { "place" } else { "places" }
    )]
}

/// Whether a structure element's kids (`/K`) include content of its own, a marked-content
/// number or reference, rather than only other elements.
fn has_own_content(element: &[u8]) -> bool {
    let Some(at) = find_key(element, b"/K") else {
        return false;
    };
    let kids = trim_start(&element[at + 2..]);
    let kids = match kids.strip_prefix(b"[") {
        Some(inside) => &inside[..find(inside, b"]").unwrap_or(inside.len())],
        None => kids,
    };
    if contains(kids, b"/MCR") {
        return true;
    }
    // Numbers: `n g R` is another element, a number on its own is content.
    let mut rest = kids;
    while let Some((_, after)) = number(rest) {
        if let Some((_, after_generation)) = number(after)
            && trim_start(after_generation).starts_with(b"R")
        {
            rest = &trim_start(after_generation)[1..];
            continue;
        }
        return true;
    }
    false
}

/// What is needed of a PDF's cross-reference table and trailer.
struct File<'a> {
    pdf: &'a [u8],
    /// Where its table is.
    xref: usize,
    trailer: Vec<u8>,
    root: u32,
    size: u32,
    offsets: HashMap<u32, usize>,
}

impl<'a> File<'a> {
    fn read(pdf: &'a [u8]) -> Result<Self, String> {
        let unreadable = |what: &str| format!("its {what} could not be read");
        let start = rfind(pdf, b"startxref").ok_or_else(|| unreadable("end"))?;
        let xref = number(&pdf[start + 9..])
            .and_then(|(xref, _)| usize::try_from(xref).ok())
            .filter(|&xref| xref < start)
            .ok_or_else(|| unreadable("end"))?;
        // Only a table, as Chromium writes it: not a cross-reference stream.
        let mut rest = pdf[xref..]
            .strip_prefix(b"xref")
            .ok_or_else(|| unreadable("cross-reference table"))?;
        let mut offsets = HashMap::new();
        loop {
            rest = trim_start(rest);
            if rest.starts_with(b"trailer") {
                break;
            }
            let table = || unreadable("cross-reference table");
            let (first, after) = number(rest).ok_or_else(table)?;
            let (count, after) = number(after).ok_or_else(table)?;
            rest = trim_start(after);
            for index in 0..count {
                let entry = rest.get(..20).ok_or_else(table)?;
                let (offset, _) = number(entry).ok_or_else(table)?;
                if entry[17] == b'n' {
                    let offset = usize::try_from(offset).map_err(|_| table())?;
                    offsets.insert(u32::try_from(first + index).map_err(|_| table())?, offset);
                }
                rest = &rest[20..];
            }
        }
        let trailer = pdf
            .get(pdf.len() - rest.len() + 7..start)
            .ok_or_else(|| unreadable("trailer"))?
            .to_vec();
        let root = reference(&trailer, b"/Root").ok_or_else(|| unreadable("catalog"))?;
        let size = number_after(&trailer, b"/Size")
            .and_then(|size| u32::try_from(size).ok())
            .ok_or_else(|| unreadable("trailer"))?;
        Ok(File {
            pdf,
            xref,
            trailer,
            root,
            size,
            offsets,
        })
    }

    /// The text of an object that is a dictionary, from `<<` to `>>`.
    fn object(&self, number: u32) -> Result<&'a [u8], String> {
        let missing = || format!("object {number} could not be read");
        let start = *self.offsets.get(&number).ok_or_else(missing)?;
        let text = self.pdf.get(start..).ok_or_else(missing)?;
        let header = format!("{number} 0 obj");
        let body = trim_start(text.strip_prefix(header.as_bytes()).ok_or_else(missing)?);
        let end = find(body, b"endobj").ok_or_else(missing)?;
        let body = trim_end(&body[..end]);
        // A stream ends with endstream instead.
        if body.starts_with(b"<<") && body.ends_with(b">>") {
            Ok(body)
        } else {
            Err(missing())
        }
    }
}

/// The types of the structure elements in `pdf`.
fn structure_types(pdf: &[u8]) -> BTreeSet<String> {
    let mut kinds = BTreeSet::new();
    let mut rest = pdf;
    while let Some(at) = find(rest, b"/Type /StructElem") {
        rest = &rest[at + 17..];
        let object = &rest[..find(rest, b"endobj").unwrap_or(rest.len())];
        if let Some(kind) = name_after(object, b"/S") {
            kinds.insert(kind);
        }
    }
    kinds
}

/// What each type that PDF 1.7 does not have is to be read as.
fn role_map(kinds: &BTreeSet<String>) -> BTreeMap<String, &'static str> {
    kinds
        .iter()
        .filter(|kind| !STANDARD.contains(&kind.as_str()))
        .map(|kind| (kind.clone(), standard_for(kind)))
        .collect()
}

/// The dictionary `dictionary` with `entries` added at its end.
fn with_entries(dictionary: &[u8], entries: &str) -> Result<Vec<u8>, String> {
    let end = rfind(dictionary, b">>").ok_or("a dictionary could not be read")?;
    let mut out = dictionary[..end].to_vec();
    out.extend_from_slice(entries.as_bytes());
    out.extend_from_slice(&dictionary[end..]);
    Ok(out)
}

/// XMP metadata with the title and the PDF/UA-1 identifier.
fn xmp(title: &str) -> String {
    let title: String = title
        .chars()
        .map(|c| match c {
            '&' => "&amp;".into(),
            '<' => "&lt;".into(),
            '>' => "&gt;".into(),
            '"' => "&quot;".into(),
            c => c.to_string(),
        })
        .collect();
    format!(
        "<?xpacket begin=\"\u{feff}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\n\
         <x:xmpmeta xmlns:x=\"adobe:ns:meta/\">\n\
         <rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\n\
         <rdf:Description rdf:about=\"\"\n \
         xmlns:dc=\"http://purl.org/dc/elements/1.1/\"\n \
         xmlns:pdfuaid=\"http://www.aiim.org/pdfua/ns/id/\">\n\
         <dc:format>application/pdf</dc:format>\n\
         <dc:title><rdf:Alt><rdf:li xml:lang=\"x-default\">{title}</rdf:li></rdf:Alt></dc:title>\n\
         <pdfuaid:part>1</pdfuaid:part>\n\
         </rdf:Description>\n\
         </rdf:RDF>\n\
         </x:xmpmeta>\n\
         <?xpacket end=\"w\"?>"
    )
}

fn find(text: &[u8], part: &[u8]) -> Option<usize> {
    text.windows(part.len()).position(|window| window == part)
}

fn rfind(text: &[u8], part: &[u8]) -> Option<usize> {
    text.windows(part.len()).rposition(|window| window == part)
}

fn contains(text: &[u8], part: &[u8]) -> bool {
    find(text, part).is_some()
}

fn trim_start(text: &[u8]) -> &[u8] {
    let start = text.iter().position(|b| !b.is_ascii_whitespace());
    &text[start.unwrap_or(text.len())..]
}

fn trim_end(text: &[u8]) -> &[u8] {
    let end = text.iter().rposition(|b| !b.is_ascii_whitespace());
    &text[..end.map_or(0, |end| end + 1)]
}

/// The whole number at the start of `text`, after any white space, and what follows it.
fn number(text: &[u8]) -> Option<(u64, &[u8])> {
    let text = trim_start(text);
    let digits = text.iter().take_while(|b| b.is_ascii_digit()).count();
    let value = std::str::from_utf8(&text[..digits]).ok()?.parse().ok()?;
    Some((value, &text[digits..]))
}

/// The number that follows the key `key` in a dictionary.
fn number_after(dictionary: &[u8], key: &[u8]) -> Option<u64> {
    let at = find_key(dictionary, key)?;
    number(&dictionary[at + key.len()..]).map(|(value, _)| value)
}

/// The object number of a reference, `n 0 R`, that follows the key `key` in a dictionary.
fn reference(dictionary: &[u8], key: &[u8]) -> Option<u32> {
    let at = find_key(dictionary, key)?;
    let (object, rest) = number(&dictionary[at + key.len()..])?;
    let (generation, rest) = number(rest)?;
    (generation == 0 && trim_start(rest).starts_with(b"R")).then_some(u32::try_from(object).ok()?)
}

/// The name, without its slash, that follows the key `key` in a dictionary.
fn name_after(dictionary: &[u8], key: &[u8]) -> Option<String> {
    let at = find_key(dictionary, key)?;
    let rest = trim_start(&dictionary[at + key.len()..]).strip_prefix(b"/")?;
    let end = rest.iter().position(|&b| is_delimiter(b)).unwrap_or(rest.len());
    (end > 0).then(|| String::from_utf8_lossy(&rest[..end]).into_owned())
}

/// The array, `[` to `]`, that follows the key `key` in a dictionary.
fn array<'t>(dictionary: &'t [u8], key: &[u8]) -> Option<&'t [u8]> {
    let at = find_key(dictionary, key)?;
    let rest = trim_start(&dictionary[at + key.len()..]);
    let end = find(rest, b"]")?;
    rest.starts_with(b"[").then(|| &rest[..=end])
}

/// The literal string, `(` to `)`, that follows the key `key` in a dictionary, as bytes read as
/// Latin-1, which is enough for an address.
fn literal_after(dictionary: &[u8], key: &[u8]) -> Option<String> {
    // The key's name can be a value too, as in /S /URI.
    let mut from = 0;
    let rest = loop {
        let at = from + find_key(&dictionary[from..], key)?;
        from = at + key.len();
        if let Some(rest) = trim_start(&dictionary[from..]).strip_prefix(b"(") {
            break rest;
        }
    };
    let (mut out, mut depth, mut bytes) = (Vec::new(), 0, rest.iter().copied());
    while let Some(byte) = bytes.next() {
        match byte {
            b'\\' => match bytes.next()? {
                b'n' => out.push(b'\n'),
                b'r' => out.push(b'\r'),
                b't' => out.push(b'\t'),
                b'b' => out.push(8),
                b'f' => out.push(12),
                digit @ b'0'..=b'7' => {
                    // Up to three octal digits.
                    let mut value = u32::from(digit - b'0');
                    let mut more = bytes.clone();
                    for _ in 0..2 {
                        match more.next() {
                            Some(digit @ b'0'..=b'7') => {
                                value = value * 8 + u32::from(digit - b'0');
                                bytes.next();
                            }
                            _ => break,
                        }
                    }
                    out.push(value as u8);
                }
                b'\n' | b'\r' => {}
                other => out.push(other),
            },
            b'(' => {
                depth += 1;
                out.push(byte);
            }
            b')' if depth == 0 => return Some(out.iter().map(|&b| char::from(b)).collect()),
            b')' => {
                depth -= 1;
                out.push(byte);
            }
            _ => out.push(byte),
        }
    }
    None
}

/// `text` as a PDF text string: a literal string if it is ASCII, else UTF-16 with a byte-order
/// mark.
fn text_string(text: &str) -> String {
    if text.is_ascii() {
        let mut out = String::from("(");
        for c in text.chars() {
            match c {
                '(' | ')' | '\\' => {
                    out.push('\\');
                    out.push(c);
                }
                '\n' => out += "\\n",
                '\r' => out += "\\r",
                c if c.is_ascii_control() => out += " ",
                c => out.push(c),
            }
        }
        out + ")"
    } else {
        let mut out = String::from("<FEFF");
        for unit in text.encode_utf16() {
            out += &format!("{unit:04X}");
        }
        out + ">"
    }
}

/// The text of each link in `html`, by its address, as the reader sees it: the first link to an
/// address, and one with text, is the one.
pub fn link_texts(html: &str) -> HashMap<String, String> {
    let mut links = HashMap::new();
    let mut rest = html;
    while let Some(at) = rest.find("<a ") {
        rest = &rest[at + 3..];
        let Some(tag_end) = rest.find('>') else { break };
        let tag = &rest[..tag_end];
        let Some(end) = rest.find("</a>") else { break };
        let inner = &rest[tag_end + 1..end.max(tag_end + 1)];
        rest = &rest[tag_end + 1..];
        let Some(href) = attribute(tag, "href") else {
            continue;
        };
        let text = collapse(&unescape(&strip_tags(inner)));
        if !text.is_empty() {
            links.entry(unescape(href)).or_insert(text);
        }
    }
    links
}

/// The value of an attribute in an HTML tag, as Pandoc writes them: in double quotes.
fn attribute<'t>(tag: &'t str, name: &str) -> Option<&'t str> {
    let mut from = 0;
    while let Some(at) = tag[from..].find(&format!("{name}=\"")) {
        let at = from + at;
        let before = tag[..at].chars().next_back();
        let start = at + name.len() + 2;
        if before.is_none_or(char::is_whitespace) {
            return Some(&tag[start..start + tag[start..].find('"')?]);
        }
        from = start;
    }
    None
}

fn strip_tags(html: &str) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    for c in html.chars() {
        match c {
            '<' => in_tag = true,
            '>' if in_tag => in_tag = false,
            c if !in_tag => out.push(c),
            _ => {}
        }
    }
    out
}

fn unescape(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out += &rest[..at];
        rest = &rest[at..];
        let entity = rest.find(';').filter(|&end| end <= 10).map(|end| &rest[1..end]);
        let c = entity.and_then(|entity| match entity {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            "nbsp" => Some(' '),
            _ => {
                let number = entity.strip_prefix('#')?;
                let code = match number.strip_prefix(['x', 'X']) {
                    Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                    None => number.parse().ok()?,
                };
                char::from_u32(code)
            }
        });
        match (c, entity) {
            (Some(c), Some(entity)) => {
                out.push(c);
                rest = &rest[entity.len() + 2..];
            }
            _ => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out + rest
}

fn collapse(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Where the key `key` is in a dictionary: the name itself, not one it begins.
fn find_key(dictionary: &[u8], key: &[u8]) -> Option<usize> {
    let mut from = 0;
    while let Some(at) = find(&dictionary[from..], key) {
        let at = from + at;
        if dictionary.get(at + key.len()).is_none_or(|&b| is_delimiter(b)) {
            return Some(at);
        }
        from = at + 1;
    }
    None
}

fn is_delimiter(byte: u8) -> bool {
    byte.is_ascii_whitespace() || b"()<>[]{}/%".contains(&byte)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tagged PDF laid out as Chromium writes one.
    fn printed() -> Vec<u8> {
        let objects = [
            "<</Title (Notes)\n/Producer (Skia/PDF m158)>>",
            "<</Type /Pages\n/Count 0\n/Kids []>>",
            "<</Type /StructTreeRoot\n/K 4 0 R\n/ParentTreeNextKey 0>>",
            "<</Type /StructElem\n/S /Document\n/P 3 0 R\n/K [5 0 R 6 0 R]>>",
            "<</Type /StructElem\n/S /Strong\n/P 4 0 R>>",
            "<</Type /StructElem\n/S /Em\n/P 4 0 R>>",
            "<</Type /Catalog\n/Pages 2 0 R\n/MarkInfo <</Type /MarkInfo\n/Marked true>>\n\
             /StructTreeRoot 3 0 R\n/Lang (en-US)>>",
            "<</Type /Annot\n/Subtype /Link\n/A <</Type /Action\n/S /URI\n\
             /URI (https://example.com/a\\(1\\)/)>>\n/StructParent 1>>",
            "<</Type /Annot\n/Subtype /Link\n/Dest [2 0 R /XYZ 0 0 0]>>",
        ];
        build(&objects, 7)
    }

    /// A PDF of `objects`, numbered from 1, with object `root` as its catalog.
    fn build(objects: &[&str], root: usize) -> Vec<u8> {
        let mut pdf = b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n".to_vec();
        let mut offsets = Vec::new();
        for (index, object) in objects.iter().enumerate() {
            offsets.push(pdf.len());
            pdf.extend_from_slice(format!("{} 0 obj\n{object}\nendobj\n", index + 1).as_bytes());
        }
        let xref = pdf.len();
        pdf.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes());
        for offset in offsets {
            pdf.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
        }
        pdf.extend_from_slice(
            format!(
                "trailer\n<</Size {}\n/Root {root} 0 R\n/Info 1 0 R>>\nstartxref\n{xref}\n%%EOF",
                objects.len() + 1
            )
            .as_bytes(),
        );
        pdf
    }

    /// As `link_texts` reads them from the page; Chromium adds a slash.
    fn links() -> HashMap<String, String> {
        link_texts(r#"<p><a href="https://example.com/a(1)" class="x">Café <em>menu</em></a></p>"#)
    }

    fn text(pdf: &[u8]) -> String {
        String::from_utf8_lossy(pdf).into_owned()
    }

    #[test]
    fn types_of_pdf_2_are_mapped_and_metadata_added() {
        let pdf = printed();
        let done = finish(&pdf, "A & <B>", &links()).unwrap();
        assert!(done.starts_with(&pdf), "the update is added to the end");
        let file = File::read(&done).unwrap();
        assert_eq!((file.root, file.size), (7, 11));
        let root = text(file.object(3).unwrap());
        assert!(root.contains("/RoleMap <<\n/Em /Span\n/Strong /Span\n>>"), "{root}");
        let catalog = text(file.object(7).unwrap());
        assert!(catalog.contains("/Metadata 10 0 R\n/Version /1.7>>"), "{catalog}");
        assert!(catalog.contains("/StructTreeRoot 3 0 R"));
        let xmp = text(&done[file.offsets[&10]..]);
        assert!(xmp.starts_with("10 0 obj\n<</Type /Metadata\n/Subtype /XML"));
        assert!(xmp.contains("<pdfuaid:part>1</pdfuaid:part>"));
        assert!(xmp.contains(">A &amp; &lt;B&gt;</rdf:li>"));
        let trailer = text(&file.trailer);
        assert!(trailer.contains("/Info 1 0 R") && trailer.contains(&format!("/Prev {}", File::read(&pdf).unwrap().xref)));
    }

    #[test]
    fn the_length_of_the_metadata_is_its_bytes() {
        let done = finish(&printed(), "Café", &links()).unwrap();
        let file = File::read(&done).unwrap();
        let object = &done[file.offsets[&10]..];
        let length = number_after(object, b"/Length").unwrap() as usize;
        let start = find(object, b"stream\n").unwrap() + 7;
        assert_eq!(&object[start + length..start + length + 10], b"\nendstream");
    }

    #[test]
    fn only_a_tagged_pdf_as_printed_is_changed() {
        // Updated already: its table is not the whole story.
        let done = finish(&printed(), "Notes", &links()).unwrap();
        assert!(finish(&done, "Notes", &links()).is_err());
        // The same length, so that the table stays right.
        let mut untagged = printed();
        let at = rfind(&untagged, b"/StructTreeRoot 3").unwrap();
        untagged[at + 14] = b'X';
        assert_eq!(finish(&untagged, "Notes", &links()).unwrap(), untagged);
    }

    #[test]
    fn standard_types_are_not_mapped() {
        let kinds = ["P", "H1", "Strong", "Title", "LI"].map(String::from).into();
        let map = role_map(&kinds);
        assert_eq!(map.into_iter().collect::<Vec<_>>(), [("Strong".into(), "Span"), ("Title".into(), "P")]);
    }

    #[test]
    fn links_are_described() {
        let done = finish(&printed(), "Notes", &links()).unwrap();
        let file = File::read(&done).unwrap();
        // "Café menu" in UTF-16.
        let link = text(file.object(8).unwrap());
        assert!(link.contains("/StructParent 1\n/Contents <FEFF00430061006600E90020006D0065006E0075>>"), "{link}");
        let inside = text(file.object(9).unwrap());
        assert!(inside.ends_with("/Contents (A link to another part of this document)>>"), "{inside}");
        // With no text for it, the address.
        let done = finish(&printed(), "Notes", &HashMap::new()).unwrap();
        let link = text(File::read(&done).unwrap().object(8).unwrap());
        assert!(link.contains("/Contents (https://example.com/a\\(1\\)/)>>"), "{link}");
    }

    #[test]
    fn link_texts_are_read_from_html() {
        let html = "<a href=\"#top\">Top</a> <a id=\"x\" href=\"https://a.example/?b=1&amp;c=2\">\n\
                    A &amp; B</a> <a href=\"https://a.example/?b=1&amp;c=2\">Again</a> \
                    <a href=\"https://p.example/\"><img src=\"p.png\" alt=\"\"></a> <a data-href=\"no\">x</a>";
        let links = link_texts(html);
        assert_eq!(links["#top"], "Top");
        assert_eq!(links["https://a.example/?b=1&c=2"], "A & B");
        assert!(!links.contains_key("https://p.example/") && links.len() == 2);
    }

    #[test]
    fn literal_strings_are_read_and_written() {
        assert_eq!(literal_after(b"<</URI (a\\(b\\) (c) \\101\\\\)>>", b"/URI"), Some("a(b) (c) A\\".into()));
        assert_eq!(text_string("a(b)\\"), "(a\\(b\\)\\\\)");
        assert_eq!(text_string("é"), "<FEFF00E9>");
    }

    #[test]
    fn content_among_a_tables_rows_is_found() {
        let element = |kind: &str, kids: &str| {
            format!("1 0 obj\n<</Type /StructElem\n/S /{kind}\n/P 2 0 R\n/K {kids}>>\nendobj\n")
        };
        // As Chromium tags a table whose borders collapse: the lines among the rows.
        let collapsed = element("Table", "[20 0 R 4 25 0 R]") + &element("TR", "[21 0 R 22 0 R]");
        assert_eq!(problems(collapsed.as_bytes()).len(), 1);
        assert!(problems(collapsed.as_bytes())[0].ends_with("was found in 1 place."));
        let on_another_page = element("TR", "[21 0 R <</Type /MCR\n/MCID 3>>]");
        assert_eq!(problems(on_another_page.as_bytes()).len(), 1);
        // Cells have content of their own; tables and rows with only elements are right.
        let separate = element("Table", "[20 0 R 25 0 R]")
            + &element("TR", "21 0 R")
            + &element("TH", "[3 103 0 R]")
            + &element("TD", "7");
        assert_eq!(problems(separate.as_bytes()), Vec::<String>::new());
    }

    #[test]
    fn list_items_get_one_body() {
        let objects = [
            "<</Title (List)>>",
            "<</Type /Pages\n/Count 0\n/Kids []>>",
            "<</Type /StructTreeRoot\n/K 4 0 R>>",
            "<</Type /StructElem\n/S /L\n/P 3 0 R\n/K [5 0 R 8 0 R 10 0 R 13 0 R]>>",
            // As Chromium tags an item: its label, then its text.
            "<</Type /StructElem\n/S /LI\n/P 4 0 R\n/K [6 0 R 7 0 R]>>",
            "<</Type /StructElem\n/S /Lbl\n/P 5 0 R\n/Pg 2 0 R\n/K 0>>",
            "<</Type /StructElem\n/S /P\n/P 5 0 R\n/Pg 2 0 R\n/K 1>>",
            // A task, with no label.
            "<</Type /StructElem\n/S /LI\n/P 4 0 R\n/K 9 0 R>>",
            "<</Type /StructElem\n/S /NonStruct\n/P 8 0 R\n/K 2>>",
            // Right already.
            "<</Type /StructElem\n/S /LI\n/P 4 0 R\n/K [11 0 R 12 0 R]>>",
            "<</Type /StructElem\n/S /Lbl\n/P 10 0 R\n/K 3>>",
            "<</Type /StructElem\n/S /LBody\n/P 10 0 R\n/K 4>>",
            // Content of its own: left alone.
            "<</Type /StructElem\n/S /LI\n/P 4 0 R\n/K [6 0 R 5]>>",
            "<</Type /Catalog\n/Pages 2 0 R\n/StructTreeRoot 3 0 R\n/Metadata 1 0 R>>",
        ];
        let pdf = build(&objects, 14);
        let done = finish(&pdf, "List", &HashMap::new()).unwrap();
        let file = File::read(&done).unwrap();
        assert_eq!(file.size, 17);
        let object = |number| text(file.object(number).unwrap());
        assert_eq!(object(5), "<</Type /StructElem\n/S /LI\n/P 4 0 R\n/K [6 0 R 15 0 R]>>");
        assert_eq!(object(15), "<</Type /StructElem\n/S /LBody\n/P 5 0 R\n/K [7 0 R]>>");
        assert_eq!(object(7), "<</Type /StructElem\n/S /P\n/P 15 0 R\n/Pg 2 0 R\n/K 1>>");
        assert_eq!(object(8), "<</Type /StructElem\n/S /LI\n/P 4 0 R\n/K [16 0 R]>>");
        assert_eq!(object(16), "<</Type /StructElem\n/S /LBody\n/P 8 0 R\n/K [9 0 R]>>");
        assert_eq!(object(9), "<</Type /StructElem\n/S /NonStruct\n/P 16 0 R\n/K 2>>");
        // Only the update's own objects are in its table: the label, the item that is right
        // already and the one with content of its own are not changed.
        let mut updated: Vec<u32> = file.offsets.keys().copied().collect();
        updated.sort_unstable();
        assert_eq!(updated, [5, 7, 8, 9, 15, 16]);
    }

    #[test]
    fn keys_are_whole_names() {
        assert_eq!(reference(b"<</RootX 4 0 R\n/Root 7 0 R>>", b"/Root"), Some(7));
        assert_eq!(name_after(b"<</Size 3 /S /Strong>>", b"/S"), Some("Strong".into()));
        assert_eq!(array(b"<</ID [<01> <02>]>>", b"/ID"), Some(&b"[<01> <02>]"[..]));
    }
}
