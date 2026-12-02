//! Pandoc, which the user installs: finding it, checking its version, and having it turn a page
//! into a Word document or HTML.
//!
//! Pandoc is run by its full path, without a shell or a console window, with a time limit, and in
//! its sandbox, where it reads only the files it is told of. The page goes to it as JSON (see
//! `markdown::to_pandoc`) and what it makes of it comes back, both through pipes.

use crate::markdown::{
    ExportFormat, PANDOC_API_VERSION, PictureFile, Place, about, pictures, places, to_pandoc,
};
use crate::themes::Theme;
use serde_json::Value;
use std::collections::HashMap;
use std::ffi::OsString;
use std::io::{Read, Write};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Where to get Pandoc, and how to install it for just this user (it needs no administrator).
pub const DOWNLOAD_URL: &str = "https://pandoc.org/installing.html";
pub const INSTALL_COMMAND: &str = "winget install --source winget --exact --id JohnMacFarlane.Pandoc";

/// The oldest version export was tested with.
const OLDEST: [u64; 3] = [3, 1, 11];
const PROGRAM: &str = "pandoc.exe";
/// The styles of exported documents; see tools/word-reference.ps1.
const REFERENCE: &[u8] = include_bytes!("../assets/word-reference.docx");
const CHECK_TIME: Duration = Duration::from_secs(20);
const EXPORT_TIME: Duration = Duration::from_secs(120);

/// A Pandoc that can be used.
#[derive(Clone, Debug, PartialEq)]
pub struct Pandoc {
    pub path: PathBuf,
    pub version: String,
}

/// Why there is no Pandoc to use.
#[derive(Clone, Debug, PartialEq)]
pub enum Missing {
    NotInstalled,
    /// There is one, but not one that can be used, for this reason.
    Unusable(String),
}

/// Finds Pandoc: the one chosen in Settings, or else the first one installed. This starts it.
pub fn find(chosen: Option<&Path>) -> Result<Pandoc, Missing> {
    let path = match chosen {
        Some(path) if path.is_file() => path.to_path_buf(),
        Some(path) => {
            return Err(Missing::Unusable(format!(
                "It is no longer at {}.",
                path.display()
            )));
        }
        None => candidates(|name| std::env::var_os(name))
            .into_iter()
            .find(|path| path.is_file())
            .ok_or(Missing::NotInstalled)?,
    };
    check(path).map_err(Missing::Unusable)
}

/// Whether a file picked as Pandoc has its name; anything else is not run.
pub fn is_program(path: &Path) -> bool {
    path.file_name()
        .is_some_and(|name| name.eq_ignore_ascii_case(PROGRAM))
}

/// Where Pandoc may be, best first. Its installer's folders come before PATH, which an app that
/// is already running has from before the installation.
fn candidates(variable: impl Fn(&str) -> Option<OsString>) -> Vec<PathBuf> {
    let installed = ["LOCALAPPDATA", "ProgramFiles"]
        .into_iter()
        .filter_map(&variable)
        .map(|folder| PathBuf::from(folder).join("Pandoc"));
    let path = variable("PATH").unwrap_or_default();
    installed
        .chain(std::env::split_paths(&path))
        // Not in whatever folder happens to be the current one.
        .filter(|folder| folder.is_absolute())
        .map(|folder| folder.join(PROGRAM))
        .collect()
}

/// Asks the Pandoc at `path` for its version, and whether it reads documents as they are written
/// here.
fn check(path: PathBuf) -> Result<Pandoc, String> {
    let folder = std::env::temp_dir();
    let output = run(&path, &["--version"], &folder, &[], CHECK_TIME)?;
    let text = String::from_utf8_lossy(&output.bytes);
    let version = text
        .lines()
        .next()
        .and_then(read_version)
        .ok_or("It did not say what version it is.")?;
    if !is_at_least(&version, &OLDEST) {
        let oldest = OLDEST.map(|number| number.to_string()).join(".");
        return Err(format!(
            "Version {version} is too old: {oldest} or later is needed."
        ));
    }
    let arguments = ["--from=markdown", "--to=json", "--sandbox"];
    let output = run(&path, &arguments, &folder, &[], CHECK_TIME)?;
    let empty: Value = serde_json::from_slice(&output.bytes).unwrap_or_default();
    let api = &empty["pandoc-api-version"];
    if PANDOC_API_VERSION
        .iter()
        .enumerate()
        .any(|(index, number)| api[index] != *number)
    {
        return Err(format!(
            "Version {version} is too new for this version of the app."
        ));
    }
    Ok(Pandoc { path, version })
}

/// The version in the first line of `pandoc --version`, as in "pandoc.exe 3.14".
fn read_version(line: &str) -> Option<String> {
    let (name, version) = line.trim().split_once(' ')?;
    let version = version.trim();
    let numbers = version.split('.').all(|part| part.parse::<u64>().is_ok());
    (name.to_ascii_lowercase().starts_with("pandoc") && numbers).then(|| version.to_string())
}

fn is_at_least(version: &str, oldest: &[u64]) -> bool {
    let numbers: Vec<u64> = version.split('.').filter_map(|n| n.parse().ok()).collect();
    numbers.as_slice() >= oldest
}

/// What an export left out, for the user.
pub type Notes = Vec<String>;

/// The file that `print_html` writes.
pub const PRINT_FILE: &str = "page.html";

/// Writes the page as HTML to be printed to `target`, in a folder of its own.
pub fn print_html(
    pandoc: &Pandoc,
    markdown: &str,
    theme: &Theme,
    target: &Path,
) -> Result<(Folder, Notes), String> {
    let (body, notes) =
        convert_html(pandoc, ExportFormat::Pdf, markdown, crate::download::get)?;
    // No contents: a PDF has bookmarks.
    let document = html_document(&body, markdown, &[], theme, target);
    let folder = Folder::new().map_err(|error| format!("No room to work in: {error}"))?;
    std::fs::write(folder.0.join(PRINT_FILE), document)
        .map_err(|error| format!("A temporary file could not be written: {error}"))?;
    Ok((folder, notes))
}

fn html_document(
    body: &str,
    markdown: &str,
    contents: &[Place],
    theme: &Theme,
    target: &Path,
) -> String {
    let name = target.file_stem().unwrap_or_default().to_string_lossy();
    crate::html::document(body, &about(markdown), contents, &name, theme)
}

/// Writes the page in a format, in a text theme. Its pictures are
/// downloaded. (A PDF is printed: see `print_html`.)
pub fn export(
    pandoc: &Pandoc,
    format: ExportFormat,
    markdown: &str,
    theme: &Theme,
    target: &Path,
) -> Result<Notes, String> {
    let download = crate::download::get;
    let (document, notes) = match format {
        ExportFormat::Word => {
            let (document, notes) = convert(pandoc, markdown, download)?;
            let document = crate::docx::finish(&document, theme, &crate::fonts::is_installed)
                .map_err(|error| format!("Pandoc's document could not be read: {error}"))?;
            (document, notes)
        }
        ExportFormat::Html => {
            let (body, notes) = convert_html(pandoc, format, markdown, download)?;
            let contents = places(markdown);
            let document = html_document(&body, markdown, &contents, theme, target);
            (document.into_bytes(), notes)
        }
        ExportFormat::Pdf => return Err("A PDF is printed, not converted.".into()),
    };
    write_file(target, &document)?;
    Ok(notes)
}

/// Writes an exported file.
pub fn write_file(target: &Path, document: &[u8]) -> Result<(), String> {
    std::fs::write(target, document).map_err(|error| {
        const SHARING_VIOLATION: i32 = 32;
        if error.raw_os_error() == Some(SHARING_VIOLATION) {
            "The file is open in another program. Close it there and export again.".to_string()
        } else {
            format!("The file could not be written: {error}")
        }
    })
}

/// The page as a Word document, with its pictures got by `download`.
fn convert(
    pandoc: &Pandoc,
    markdown: &str,
    download: impl Fn(&str) -> Result<Vec<u8>, String>,
) -> Result<(Vec<u8>, Notes), String> {
    let folder = Folder::new().map_err(|error| format!("No room to work in: {error}"))?;
    let write = |name: &str, bytes: &[u8]| {
        std::fs::write(folder.0.join(name), bytes)
            .map_err(|error| format!("A temporary file could not be written: {error}"))
    };
    write("reference.docx", REFERENCE)?;

    let mut notes = Notes::new();
    let mut files = HashMap::new();
    for address in pictures(markdown) {
        let picture = download(&address).and_then(|bytes| match picture_kind(&bytes) {
            Some(kind) => Ok((bytes, kind)),
            None => Err("it is not a picture Word can show".to_string()),
        });
        match picture {
            Ok((bytes, kind)) => {
                let name = format!("picture{}.{kind}", files.len() + 1);
                write(&name, &bytes)?;
                let size = picture_size(&bytes).map(shown_size);
                files.insert(address, PictureFile { name, size });
            }
            Err(reason) => notes.push(format!("{address} is a link instead: {reason}.")),
        }
    }

    let mut arguments: Vec<String> = [
        "--from=json",
        "--to=docx",
        "--sandbox",
        "--reference-doc=reference.docx",
        "--output=-",
    ]
    .map(String::from)
    .to_vec();
    // The sandbox holds only the files named in options. Fonts for an e-book, which a Word
    // document takes no notice of, are the option for any number of them.
    let names = files.values().map(|file| &file.name);
    arguments.extend(names.map(|name| format!("--epub-embed-font={name}")));
    let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
    let json = to_pandoc(markdown, ExportFormat::Word, &files).to_string();
    let output = run(
        &pandoc.path,
        &arguments,
        &folder.0,
        json.as_bytes(),
        EXPORT_TIME,
    )?;
    notes.extend(warnings(&output.errors));
    // A Word document is a ZIP file.
    if !output.bytes.starts_with(b"PK") {
        return Err("Pandoc did not return a Word document.".into());
    }
    Ok((output.bytes, notes))
}

/// What is in the page as HTML, with its pictures, got by `download`, in it. Those that cannot be
/// are loaded from their addresses when the page is read, or are links in a PDF.
fn convert_html(
    pandoc: &Pandoc,
    format: ExportFormat,
    markdown: &str,
    download: impl Fn(&str) -> Result<Vec<u8>, String>,
) -> Result<(String, Notes), String> {
    let mut notes = Notes::new();
    let mut files = HashMap::new();
    for address in pictures(markdown) {
        let picture = download(&address).and_then(|bytes| {
            crate::html::picture_address(&bytes)
                .ok_or_else(|| "it is not a picture that can be kept in the page".to_string())
        });
        let name = match picture {
            Ok(name) => name,
            Err(reason) if format == ExportFormat::Pdf => {
                notes.push(format!("{address} is a link instead: {reason}."));
                continue;
            }
            Err(reason) => {
                notes.push(format!(
                    "{address} is not in the file, but shown from the web: {reason}."
                ));
                address.clone()
            }
        };
        files.insert(address, PictureFile { name, size: None });
    }
    // The first version known to have the newer name; it warns about the older one.
    let math = if is_at_least(&pandoc.version, &[3, 14]) {
        "--math-method=mathml"
    } else {
        "--mathml"
    };
    let arguments = [
        "--from=json",
        "--to=html5+task_lists",
        "--sandbox",
        math,
        "--wrap=none",
        "--email-obfuscation=none",
        "--output=-",
    ];
    let json = to_pandoc(markdown, format, &files).to_string();
    let output = run(
        &pandoc.path,
        &arguments,
        &std::env::temp_dir(),
        json.as_bytes(),
        EXPORT_TIME,
    )?;
    notes.extend(warnings(&output.errors));
    let body = String::from_utf8(output.bytes)
        .map_err(|_| "Pandoc did not return HTML.".to_string())?;
    Ok((body.replace("\r\n", "\n"), notes))
}

/// What Pandoc warns of.
fn warnings(errors: &str) -> impl Iterator<Item = String> {
    errors
        .lines()
        .filter_map(|line| line.strip_prefix("[WARNING] "))
        .map(str::to_string)
}

/// The kind of picture, of those Word and Pandoc both know, by how its file starts.
fn picture_kind(bytes: &[u8]) -> Option<&'static str> {
    const KINDS: [(&[u8], &str); 6] = [
        (b"\x89PNG\r\n\x1a\n", "png"),
        (b"\xff\xd8\xff", "jpg"),
        (b"GIF87a", "gif"),
        (b"GIF89a", "gif"),
        (b"II*\0", "tiff"),
        (b"MM\0*", "tiff"),
    ];
    KINDS
        .iter()
        .find(|(start, _)| bytes.starts_with(start))
        .map(|&(_, kind)| kind)
}

/// A picture's width and height in pixels: of a PNG, GIF or JPEG.
fn picture_size(bytes: &[u8]) -> Option<(u32, u32)> {
    let number = |at: usize, length: usize, big_end: bool| {
        let part = bytes.get(at..at + length)?;
        let add = |sum: u32, byte: &u8| sum << 8 | u32::from(*byte);
        Some(if big_end {
            part.iter().fold(0, add)
        } else {
            part.iter().rev().fold(0, add)
        })
    };
    let size = match picture_kind(bytes)? {
        "png" => (number(16, 4, true)?, number(20, 4, true)?),
        "gif" => (number(6, 2, false)?, number(8, 2, false)?),
        "jpg" => {
            // Segments, each with a marker and a length, up to the one for the frame.
            let mut at = 2;
            loop {
                if number(at, 1, true)? != 0xff {
                    return None;
                }
                match number(at + 1, 1, true)? {
                    // Padding.
                    0xff => at += 1,
                    0xc0..=0xc3 | 0xc5..=0xc7 | 0xc9..=0xcb | 0xcd..=0xcf => {
                        break (number(at + 7, 2, true)?, number(at + 5, 2, true)?);
                    }
                    _ => at += 2 + number(at + 2, 2, true)? as usize,
                }
            }
        }
        _ => return None,
    };
    (size.0 > 0 && size.1 > 0).then_some(size)
}

/// The size to show a picture at: as in the editor, its own, if it fits the width of the page
/// and is no higher than 320px.
fn shown_size((width, height): (u32, u32)) -> (u32, u32) {
    /// Letter paper less the margins.
    const MAX_WIDTH: f64 = 688.0;
    const MAX_HEIGHT: f64 = 320.0;
    let (width, height) = (f64::from(width), f64::from(height));
    let scale = (MAX_WIDTH / width).min(MAX_HEIGHT / height).min(1.0);
    let scaled = |length: f64| (length * scale).round().max(1.0) as u32;
    (scaled(width), scaled(height))
}

/// A folder of its own for one export, deleted after it.
#[derive(Debug)]
pub struct Folder(PathBuf);

impl Folder {
    pub fn path(&self) -> &Path {
        &self.0
    }

    fn new() -> std::io::Result<Self> {
        static COUNT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let time = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |time| time.as_nanos());
        let count = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let name = format!("article-manager-{}-{time}-{count}", std::process::id());
        let path = std::env::temp_dir().join(name);
        // Fails if there is one already.
        std::fs::create_dir(&path)?;
        Ok(Self(path))
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        _ = std::fs::remove_dir_all(&self.0);
    }
}

#[derive(Debug)]
struct Output {
    bytes: Vec<u8>,
    errors: String,
}

/// Runs a program in `folder`, with `input`, and waits for it.
fn run(
    program: &Path,
    arguments: &[&str],
    folder: &Path,
    input: &[u8],
    time: Duration,
) -> Result<Output, String> {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let mut child = Command::new(program)
        .args(arguments)
        .current_dir(folder)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|error| format!("Pandoc could not be started: {error}"))?;
    let (stdin, stdout, stderr) = (child.stdin.take(), child.stdout.take(), child.stderr.take());
    // All three at once, so that neither side waits for the other with a full pipe.
    let (status, bytes, errors) = std::thread::scope(|scope| {
        scope.spawn(move || {
            if let Some(mut stdin) = stdin {
                // Pandoc says what is wrong if it stops reading.
                _ = stdin.write_all(input);
            }
        });
        let bytes = scope.spawn(move || read_all(stdout));
        let errors = scope.spawn(move || read_all(stderr));
        let end = Instant::now() + time;
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break Ok(status),
                Ok(None) if Instant::now() < end => {
                    std::thread::sleep(Duration::from_millis(10));
                }
                Ok(None) => {
                    _ = child.kill();
                    _ = child.wait();
                    break Err("Pandoc took too long, and was stopped.".to_string());
                }
                Err(error) => {
                    _ = child.kill();
                    break Err(format!("Pandoc was lost: {error}"));
                }
            }
        };
        (
            status,
            bytes.join().unwrap_or_default(),
            errors.join().unwrap_or_default(),
        )
    });
    let errors = String::from_utf8_lossy(&errors).into_owned();
    let status = status?;
    if status.success() {
        Ok(Output { bytes, errors })
    } else {
        let reason = errors.lines().next().unwrap_or("it gave no reason").trim();
        Err(format!("Pandoc failed: {reason}"))
    }
}

fn read_all(pipe: Option<impl Read>) -> Vec<u8> {
    let mut bytes = Vec::new();
    if let Some(mut pipe) = pipe {
        _ = pipe.read_to_end(&mut bytes);
    }
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_are_read_and_compared() {
        assert_eq!(read_version("pandoc.exe 3.14").as_deref(), Some("3.14"));
        assert_eq!(read_version("pandoc 3.1.11\r").as_deref(), Some("3.1.11"));
        assert_eq!(read_version("Something else 1.0"), None);
        assert_eq!(read_version(""), None);
        for version in ["3.1.11", "3.1.11.1", "3.2", "3.14", "4.0"] {
            assert!(is_at_least(version, &OLDEST), "{version}");
        }
        for version in ["2.19.2", "3.0", "3.1", "3.1.10"] {
            assert!(!is_at_least(version, &OLDEST), "{version}");
        }
    }

    #[test]
    fn installed_folders_come_before_path_and_relative_ones_are_left_out() {
        let found = candidates(|name| {
            Some(match name {
                "LOCALAPPDATA" => r"C:\Users\a\AppData\Local".into(),
                "ProgramFiles" => r"C:\Program Files".into(),
                _ => r".;tools;;D:\tools".into(),
            })
        });
        let expected = [
            r"C:\Users\a\AppData\Local\Pandoc\pandoc.exe",
            r"C:\Program Files\Pandoc\pandoc.exe",
            r"D:\tools\pandoc.exe",
        ];
        assert_eq!(found, expected.map(PathBuf::from));
        assert!(candidates(|_| None).is_empty());
    }

    #[test]
    fn a_chosen_pandoc_that_is_gone_is_reported() {
        let path = Path::new(r"C:\nowhere\pandoc.exe");
        assert!(matches!(find(Some(path)), Err(Missing::Unusable(_))));
        assert!(is_program(path));
        assert!(!is_program(Path::new(r"C:\nowhere\other.exe")));
    }

    #[test]
    fn a_program_that_takes_too_long_is_stopped() {
        let system = std::env::var("SystemRoot").unwrap();
        let ping = Path::new(&system).join(r"System32\ping.exe");
        let started = Instant::now();
        let result = run(
            &ping,
            &["-n", "30", "127.0.0.1"],
            Path::new(&system),
            &[],
            Duration::from_millis(300),
        );
        assert!(result.unwrap_err().contains("too long"));
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn pictures_are_known_by_how_they_start() {
        assert_eq!(picture_kind(b"\x89PNG\r\n\x1a\nrest"), Some("png"));
        assert_eq!(picture_kind(b"<!doctype html>"), None);
    }

    #[test]
    fn pictures_are_shown_at_the_size_the_editor_has() {
        let png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\x01\x90\0\0\0\xc8";
        assert_eq!(picture_size(png), Some((400, 200)));
        assert_eq!(picture_size(b"GIF89a\x90\x01\xc8\0"), Some((400, 200)));
        let jpeg = b"\xff\xd8\xff\xe0\0\x04ab\xff\xc0\0\x11\x08\0\xc8\x01\x90";
        assert_eq!(picture_size(jpeg), Some((400, 200)));
        for cut in 0..jpeg.len() {
            assert_eq!(picture_size(&jpeg[..cut]), None);
        }
        assert_eq!(shown_size((400, 200)), (400, 200));
        assert_eq!(shown_size((400, 400)), (320, 320));
        assert_eq!(shown_size((1376, 100)), (688, 50));
    }

    /// Needs Pandoc, which the machines that build the app do not have: run it with
    /// `cargo test -- --ignored`. `KB_PANDOC` is the one to test, if not the installed one.
    #[test]
    #[ignore = "needs Pandoc"]
    fn samples_are_exported() {
        let chosen = std::env::var_os("KB_PANDOC").map(PathBuf::from);
        let pandoc = find(chosen.as_deref()).expect("Pandoc");
        // The smallest PNG.
        let png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x01\0\0\0\x01\x08\x06\0\0\0\x1f\x15\xc4\x89\
            \0\0\0\rIDATx\x9cc\xf8\xcf\xc0\xf0\x1f\0\x05\0\x01\xff\x89\x99=\x1d\0\0\0\0IEND\xaeB`\x82";
        for sample in std::fs::read_dir("samples").unwrap() {
            let path = sample.unwrap().path();
            let markdown = std::fs::read_to_string(&path).unwrap();
            let (document, notes) =
                convert(&pandoc, &markdown, |_| Ok(png.to_vec())).expect("export");
            assert!(notes.is_empty(), "{}: {notes:?}", path.display());
            if let Some(folder) = std::env::var_os("KB_EXPORT_FOLDER") {
                let name = path.with_extension("docx");
                let target = Path::new(&folder).join(name.file_name().unwrap());
                let document = crate::docx::finish(&document, &Theme::sharepoint(), &crate::fonts::is_installed).unwrap();
                std::fs::write(&target, document).unwrap();
                let html =
                    convert_html(&pandoc, ExportFormat::Html, &markdown, |_| Ok(png.to_vec())).expect("HTML");
                assert!(html.1.is_empty(), "{:?}", html.1);
                let contents = places(&markdown);
                for place in &contents {
                    assert!(html.0.contains(&format!(" id=\"{}\"", place.id)), "{place:?}");
                }
                let html =
                    crate::html::document(&html.0, &about(&markdown), &contents, "page", &Theme::sharepoint());
                std::fs::write(target.with_extension("html"), html).unwrap();
            }
        }
        // A picture that cannot be had is a link, and the rest is exported.
        let source = "![a](https://x/a.png)\n\nText";
        let (_, notes) = convert(&pandoc, source, |_| Err("gone".into())).expect("export");
        assert_eq!(notes, ["https://x/a.png is a link instead: gone."]);
        let (html, notes) =
            convert_html(&pandoc, ExportFormat::Pdf, source, |_| Err("gone".into())).expect("HTML");
        assert!(!html.contains("<img") && html.contains("href=\"https://x/a.png\""), "{html}");
        assert_eq!(notes, ["https://x/a.png is a link instead: gone."]);
        let (html, notes) =
            convert_html(&pandoc, ExportFormat::Html, source, |_| Err("gone".into())).expect("HTML");
        assert!(html.contains("<img src=\"https://x/a.png\" alt=\"a\""), "{html}");
        assert_eq!(notes.len(), 1);
        // What is in the page stays text, and all that can be told apart is.
        let source = "# T\n\n- [x] <script>a</script>\n\n==h== $x^2$\n\n<div onclick=\"a\">b</div>\n";
        let (html, notes) =
            convert_html(&pandoc, ExportFormat::Html, source, |_| Err(String::new())).expect("HTML");
        assert!(notes.is_empty(), "{notes:?}");
        assert!(!html.contains("<script") && !html.contains("<div"), "{html}");
        for part in ["<h1 id=\"t\">", "type=\"checkbox\" checked", "<mark>h</mark>", "<math "] {
            assert!(html.contains(part), "{part}: {html}");
        }
    }
}
