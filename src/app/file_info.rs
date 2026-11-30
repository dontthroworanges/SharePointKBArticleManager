//! What Windows knows about the open file, for the Document Properties pane.

use std::os::windows::fs::MetadataExt;
use std::path::Path;

#[derive(Clone, Debug, PartialEq)]
pub struct FileInfo {
    pub size: String,
    pub created: Option<String>,
    pub modified: Option<String>,
    pub read_only: bool,
}

impl FileInfo {
    pub fn read(path: &Path) -> Option<Self> {
        let data = std::fs::metadata(path).ok()?;
        Some(Self {
            size: size_label(data.file_size()),
            created: local_time(data.creation_time()),
            modified: local_time(data.last_write_time()),
            read_only: data.permissions().readonly(),
        })
    }
}

/// `number` with commas between its thousands.
pub fn grouped(number: u64) -> String {
    let digits = number.to_string();
    let mut label = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            label.push(',');
        }
        label.push(digit);
    }
    label
}

/// A file's size, as in "12.3 KB (12,595 bytes)".
fn size_label(bytes: u64) -> String {
    let plural = if bytes == 1 { "byte" } else { "bytes" };
    let exact = format!("{} {plural}", grouped(bytes));
    let mut size = bytes as f64;
    let mut unit = None;
    for next in ["KB", "MB", "GB"] {
        if size < 1024.0 {
            break;
        }
        size /= 1024.0;
        unit = Some(next);
    }
    match unit {
        Some(unit) => format!("{size:.1} {unit} ({exact})"),
        None => exact,
    }
}

/// SYSTEMTIME: year, month, day of week, day, hour, minute, second, milliseconds.
#[repr(C)]
#[derive(Default)]
struct SystemTime([u16; 8]);

#[link(name = "kernel32")]
unsafe extern "system" {
    fn FileTimeToSystemTime(file: *const [u32; 2], system: *mut SystemTime) -> i32;
    fn SystemTimeToTzSpecificLocalTime(
        zone: *const core::ffi::c_void,
        universal: *const SystemTime,
        local: *mut SystemTime,
    ) -> i32;
    fn GetDateFormatEx(
        locale: *const u16,
        flags: u32,
        date: *const SystemTime,
        format: *const u16,
        text: *mut u16,
        length: i32,
        calendar: *const u16,
    ) -> i32;
    fn GetTimeFormatEx(
        locale: *const u16,
        flags: u32,
        time: *const SystemTime,
        format: *const u16,
        text: *mut u16,
        length: i32,
    ) -> i32;
}

/// From winnls.h.
const DATE_SHORTDATE: u32 = 1;
const TIME_NOSECONDS: u32 = 2;
const LENGTH: usize = 80;

/// A file's time (FILETIME) as a date and time in the user's time zone and format. A file
/// system that does not keep the time gives 0.
fn local_time(file: u64) -> Option<String> {
    if file == 0 {
        return None;
    }
    let parts = [file as u32, (file >> 32) as u32];
    let (mut universal, mut local) = (SystemTime::default(), SystemTime::default());
    let (mut date, mut time) = ([0u16; LENGTH], [0u16; LENGTH]);
    let size = LENGTH as i32;
    let null = std::ptr::null();
    // SAFETY: the times and buffers outlive the calls, with the lengths given; a null locale
    // and time zone are the user's, and a null format is their own.
    let (date_length, time_length) = unsafe {
        if FileTimeToSystemTime(&parts, &mut universal) == 0
            || SystemTimeToTzSpecificLocalTime(std::ptr::null(), &universal, &mut local) == 0
        {
            return None;
        }
        (
            GetDateFormatEx(null, DATE_SHORTDATE, &local, null, date.as_mut_ptr(), size, null),
            GetTimeFormatEx(null, TIME_NOSECONDS, &local, null, time.as_mut_ptr(), size),
        )
    };
    // The lengths count the null at the end; 0 is a failure.
    if date_length < 1 || time_length < 1 {
        return None;
    }
    let text = |buffer: &[u16], length: i32| {
        String::from_utf16_lossy(&buffer[..length as usize - 1])
    };
    Some(format!(
        "{} {}",
        text(&date, date_length),
        text(&time, time_length)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_are_rounded_and_exact() {
        assert_eq!(size_label(1), "1 byte");
        assert_eq!(size_label(1023), "1,023 bytes");
        assert_eq!(size_label(12_595), "12.3 KB (12,595 bytes)");
        assert_eq!(size_label(3 << 20), "3.0 MB (3,145,728 bytes)");
    }

    #[test]
    fn a_file_has_its_times() {
        let path = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml"));
        let info = FileInfo::read(path).expect("the file is there");
        let modified = info.modified.expect("it has a time");
        assert!(modified.chars().any(|c| c.is_ascii_digit()));
        assert!(FileInfo::read(Path::new("no such file")).is_none());
    }
}
