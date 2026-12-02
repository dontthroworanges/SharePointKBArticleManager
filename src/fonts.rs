//! The font families installed in Windows, for Settings › Theme Manager and for Word export,
//! which needs to know which faces of a family have names of their own (see `crate::docx`).

use std::collections::BTreeSet;
use std::sync::OnceLock;

/// The installed families' names, sorted, without the vertical (`@`) ones. Read once.
pub fn installed() -> &'static [String] {
    static FONTS: OnceLock<Vec<String>> = OnceLock::new();
    FONTS.get_or_init(read).as_slice()
}

/// Whether a family of this name is installed, in any case.
pub fn is_installed(name: &str) -> bool {
    installed()
        .iter()
        .any(|font| font.eq_ignore_ascii_case(name))
}

/// GDI's LOGFONTW.
#[repr(C)]
struct LogFont {
    height: i32,
    width: i32,
    escapement: i32,
    orientation: i32,
    weight: i32,
    italic: u8,
    underline: u8,
    strike_out: u8,
    char_set: u8,
    out_precision: u8,
    clip_precision: u8,
    quality: u8,
    pitch_and_family: u8,
    face_name: [u16; 32],
}

type EnumProc =
    unsafe extern "system" fn(*const LogFont, *const core::ffi::c_void, u32, isize) -> i32;

#[link(name = "gdi32")]
unsafe extern "system" {
    fn EnumFontFamiliesExW(
        dc: isize,
        font: *const LogFont,
        proc: EnumProc,
        param: isize,
        flags: u32,
    ) -> i32;
}

#[link(name = "user32")]
unsafe extern "system" {
    fn GetDC(window: isize) -> isize;
    fn ReleaseDC(window: isize, dc: isize) -> i32;
}

/// Every character set's fonts (DEFAULT_CHARSET).
const DEFAULT_CHARSET: u8 = 1;

unsafe extern "system" fn found(
    font: *const LogFont,
    _metrics: *const core::ffi::c_void,
    _kind: u32,
    names: isize,
) -> i32 {
    // SAFETY: GDI passes a valid LOGFONTW, and `names` is the set `read` passed it, which lives
    // for the call.
    let (font, names) = unsafe { (&*font, &mut *(names as *mut BTreeSet<String>)) };
    let end = font.face_name.iter().position(|&c| c == 0).unwrap_or(32);
    let name = String::from_utf16_lossy(&font.face_name[..end]);
    if !name.is_empty() && !name.starts_with('@') {
        names.insert(name);
    }
    1
}

fn read() -> Vec<String> {
    let mut names = BTreeSet::<String>::new();
    let filter = LogFont {
        height: 0,
        width: 0,
        escapement: 0,
        orientation: 0,
        weight: 0,
        italic: 0,
        underline: 0,
        strike_out: 0,
        char_set: DEFAULT_CHARSET,
        out_precision: 0,
        clip_precision: 0,
        quality: 0,
        pitch_and_family: 0,
        face_name: [0; 32],
    };
    // SAFETY: the screen's DC is released below; the callback only reads its LOGFONTW and adds
    // to `names`, which outlives the call.
    unsafe {
        let dc = GetDC(0);
        if dc == 0 {
            return Vec::new();
        }
        EnumFontFamiliesExW(dc, &filter, found, &mut names as *mut _ as isize, 0);
        ReleaseDC(0, dc);
    }
    // Sorted as people read, not by code point.
    let mut names: Vec<String> = names.into_iter().collect();
    names.sort_by_key(|name| name.to_lowercase());
    names.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
    names
}

#[cfg(test)]
mod tests {
    #[test]
    fn windows_has_segoe_ui() {
        assert!(super::is_installed("segoe ui"));
        assert!(super::installed().iter().all(|font| !font.starts_with('@')));
    }
}
