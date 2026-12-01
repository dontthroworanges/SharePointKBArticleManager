//! A page exported as HTML: one file, with its styles and pictures in it, that needs nothing else.
//! Pandoc makes what is in the page; this puts it in a document that looks as the editor does.

use crate::markdown::About;

const STYLES: &str = include_str!("../assets/export.css");
/// What the document may do: show pictures and its own styles. It runs no scripts.
const POLICY: &str = "default-src 'none'; img-src data: https: http:; style-src 'unsafe-inline'";

/// The HTML document around `body`. `name` is its title if the page has none, and `body_size` the
/// size of normal text in points.
pub fn document(body: &str, about: &About, name: &str, body_size: f32) -> String {
    let mut head = format!(
        "<meta charset=\"utf-8\">\n\
         <meta http-equiv=\"Content-Security-Policy\" content=\"{POLICY}\">\n\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n\
         <title>{}</title>\n",
        escaped(about.title.as_deref().unwrap_or(name))
    );
    for (key, value) in &about.details {
        head += &format!("<meta name=\"{}\" content=\"{}\">\n", escaped(key), escaped(value));
    }
    let heading = match &about.title {
        // The page has no heading of its own for a title.
        Some(title) if about.show_title => format!("<h1>{}</h1>\n", escaped(title)),
        _ => String::new(),
    };
    // The check boxes say how things are; they are not for ticking.
    let body = body.replace("<input type=\"checkbox\"", "<input type=\"checkbox\" disabled");
    let rem = body_size * 4.0 / 3.0 / 16.0;
    format!(
        "<!DOCTYPE html>\n<html>\n<head>\n{head}<style>\n{STYLES}\
         :root {{ --body-size: {rem}rem; }}\n</style>\n</head>\n\
         <body>\n<main>\n{heading}{body}</main>\n</body>\n</html>\n"
    )
}

/// An address that is the picture itself, if it is of a kind browsers show.
pub fn picture_address(bytes: &[u8]) -> Option<String> {
    let kind = match bytes {
        [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n', ..] => "png",
        [0xff, 0xd8, 0xff, ..] => "jpeg",
        [b'G', b'I', b'F', b'8', b'7' | b'9', b'a', ..] => "gif",
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => "webp",
        _ => return None,
    };
    Some(format!("data:image/{kind};base64,{}", base64(bytes)))
}

fn escaped(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn base64(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for part in bytes.chunks(3) {
        let byte = |index: usize| u32::from(part.get(index).copied().unwrap_or(0));
        let bits = byte(0) << 16 | byte(1) << 8 | byte(2);
        for digit in 0..4 {
            out.push(if digit <= part.len() {
                char::from(DIGITS[(bits >> (18 - 6 * digit) & 63) as usize])
            } else {
                '='
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_is_padded() {
        for (text, code) in [("", ""), ("f", "Zg=="), ("fo", "Zm8="), ("foo", "Zm9v")] {
            assert_eq!(base64(text.as_bytes()), code);
        }
        assert_eq!(base64(&[0xff, 0xfe, 0xfd]), "//79");
    }

    #[test]
    fn only_pictures_browsers_show_are_put_in() {
        let gif = picture_address(b"GIF89a").unwrap();
        assert!(gif.starts_with("data:image/gif;base64,"));
        assert!(picture_address(b"RIFF\0\0\0\0WEBPVP8 ").is_some());
        assert!(picture_address(b"RIFF\0\0\0\0WAVEfmt ").is_none());
        assert!(picture_address(b"<!doctype html>").is_none());
    }

    #[test]
    fn titles_and_properties_are_text() {
        let about = About {
            title: Some("A <b> & \"c\"".into()),
            show_title: true,
            details: vec![("author".into(), "\"><script>".into())],
        };
        let html = document("<p>x</p>\n", &about, "file", 12.0);
        assert!(html.contains("<title>A &lt;b&gt; &amp; &quot;c&quot;</title>"));
        assert!(html.contains("<h1>A &lt;b&gt; &amp; &quot;c&quot;</h1>"));
        assert!(!html.contains("<script"));
        assert!(html.contains("--body-size: 1rem;"));
        let untitled = document("<p>x</p>\n", &About::default(), "file", 10.5);
        assert!(untitled.contains("<title>file</title>") && !untitled.contains("<h1>"));
        assert!(untitled.contains("--body-size: 0.875rem;"));
    }
}
