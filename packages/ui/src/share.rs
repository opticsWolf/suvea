//! Export + share (roadmap step 5).
//!
//! The UI produces an [`ExportBundle`] (JSON or Excel) via `menstrual_core`,
//! then hands the bytes to a [`menstrual_core::traits::Sharer`]. On desktop
//! this is [`FileSharer`], which writes the export into the data directory and
//! opens it with the OS default handler — the desktop equivalent of the share
//! sheet. On mobile targets the same [`Sharer`] trait is implemented by a thin
//! bridge to `UIActivityViewController` (iOS) / `ShareIntent` (Android); until
//! one is linked, [`menstrual_core::traits::NoopSharer`] keeps things
//! compiling.
//!
//! See [`crate::store::Store`] for where the data comes from and
//! `docs/08-sharing.md` for the "unified way" rationale.

use std::path::{Path, PathBuf};
#[cfg(any(target_os = "macos", target_os = "linux"))]
use std::process::Command;

use chrono::NaiveDate;
use menstrual_core::traits::{Sharer, SharerError};

/// Every export starts with this. Without the "ü", so that every system and
/// mail program keeps the name.
pub const EXPORT_FILE_PREFIX: &str = "Suvea export ";
/// Every doctor's report starts with this.
pub const REPORT_FILE_PREFIX: &str = "Suvea report ";

/// Which export format the UI should produce.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ExportFormat {
    /// Self-describing JSON.
    #[default]
    Json,
    /// Spreadsheet (`.xlsx`, pure-Rust `rust_xlsxwriter`).
    Excel,
}

impl ExportFormat {
    /// MIME type for the produced bytes.
    pub fn mime(&self) -> &'static str {
        match self {
            ExportFormat::Json => "application/json",
            ExportFormat::Excel => {
                "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
            }
        }
    }
}

/// User-visible file output folder for exports. Desktop writes to the user's
/// Downloads folder; mobile keeps the app data folder until a real share
/// sheet is wired (an internal path the user cannot reach).
pub fn file_output_dir(data_dir: &Path) -> PathBuf {
    let _ = data_dir;
    #[cfg(any(target_os = "android", target_os = "ios"))]
    {
        data_dir.to_path_buf()
    }
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        downloads_dir()
    }
}

/// `<home>/Downloads`. Split out so tests can verify the layout without
/// touching the real user profile.
#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub fn downloads_from_home(home: &Path) -> PathBuf {
    home.join("Downloads")
}

/// The current user's Downloads folder on desktop, or a temp fallback if no
/// home directory is known. Never used by tests to write files.
#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub fn downloads_dir() -> PathBuf {
    if let Some(home) = home_dir() {
        return downloads_from_home(&home);
    }
    std::env::temp_dir().join("Süvea Downloads")
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn home_dir() -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    {
        if let Some(up) = std::env::var_os("USERPROFILE") {
            if !up.is_empty() {
                return Some(PathBuf::from(up));
            }
        }
        match (std::env::var_os("HOMEDRIVE"), std::env::var_os("HOMEPATH")) {
            (Some(drive), Some(path)) if !drive.is_empty() && !path.is_empty() => {
                let mut s = drive;
                s.push(path);
                Some(PathBuf::from(s))
            }
            _ => None,
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        std::env::var_os("HOME")
            .filter(|h| !h.is_empty())
            .map(PathBuf::from)
    }
}

/// Name and ending of an export: `Suvea export 2026-12-27` and `json`.
pub fn export_filename(mime: &str, day: NaiveDate) -> (String, &'static str) {
    let ext = if mime.starts_with("application/json") {
        "json"
    } else if mime.starts_with("application/vnd.ms-excel")
        || mime.starts_with("application/vnd.openxmlformats-officedocument.spreadsheetml.sheet")
    {
        "xlsx"
    } else {
        "bin"
    };
    (format!("{EXPORT_FILE_PREFIX}{}", day.format("%Y-%m-%d")), ext)
}

fn today() -> NaiveDate {
    chrono::Local::now().date_naive()
}

/// Filename with extension for an export made now.
#[cfg(target_os = "ios")]
pub fn export_filename_now(mime: &str) -> String {
    let (base, ext) = export_filename(mime, today());
    format!("{base}.{ext}")
}

/// Remove the copies that iOS makes of files chosen for the import. It never
/// removes them itself, and they are not encrypted. Each lies in a folder of
/// its own in `temp`, under the name the file had.
#[cfg_attr(not(target_os = "ios"), allow(dead_code))]
pub fn cleanup_picked_files(temp: &Path) {
    let Ok(entries) = std::fs::read_dir(temp) else {
        return;
    };
    for entry in entries.flatten() {
        if entry.file_name().to_string_lossy().starts_with("WKFileUploadPanel") {
            if let Err(e) = std::fs::remove_dir_all(entry.path()) {
                tracing::warn!(error = %e, "could not remove the copy of a chosen file");
            }
        }
    }
}

/// Remove any leftover exports from an app-private folder. Called on mobile
/// startup so unencrypted exports from interrupted runs never linger there.
/// Never touches non-export app files.
#[cfg_attr(not(any(target_os = "android", target_os = "ios")), allow(dead_code))]
pub fn cleanup_app_exports(dir: &Path) -> usize {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    let mut removed = 0usize;
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if ![EXPORT_FILE_PREFIX, REPORT_FILE_PREFIX].iter().any(|prefix| name.starts_with(prefix)) {
            continue;
        }
        if path.is_file() && std::fs::remove_file(&path).is_ok() {
            removed += 1;
        }
    }
    removed
}

/// A [`Sharer`] that exports the payload:
/// - Desktop: writes to the user's Downloads folder and opens it with the OS
///   default handler (Win32 `ShellExecuteW` on Windows, no `cmd`).
/// - Android (10+ / API 29+): writes directly to the public `Downloads` folder
///   via `MediaStore.Downloads` (JNI), leaving nothing in the app-private
///   folder; returns [`SharerError::NotSupported`] on older Android releases.
/// - iOS: not used, see [`crate::share_ios`].
pub struct FileSharer {
    #[cfg_attr(any(target_os = "android", target_os = "ios"), allow(dead_code))]
    dir: PathBuf,
}

impl FileSharer {
    /// Create a sharer rooted at `dir` (user Downloads folder on desktop).
    pub fn new<P: AsRef<Path>>(dir: P) -> Self {
        Self {
            dir: dir.as_ref().to_path_buf(),
        }
    }

    /// Write the export to the user's Downloads folder (desktop via filesystem,
    /// Android 10+ via `MediaStore.Downloads`) and return the saved path.
    /// Never reports success when the export could not actually be delivered.
    pub fn share_to_file(
        &self,
        bytes: &[u8],
        mime: &str,
    ) -> Result<PathBuf, SharerError> {
        let (base, ext) = export_filename(mime, today());

        #[cfg(target_os = "android")]
        {
            let filename = format!("{base}.{ext}");
            return crate::export_android::save_to_downloads(&filename, bytes, mime);
        }

        #[cfg(target_os = "ios")]
        {
            let _ = (base, ext, bytes);
            return Err(SharerError::NotSupported);
        }

        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        {
            let path = write_new(&self.dir, &format!("{base}.{ext}"), bytes)?;

            #[cfg(not(test))]
            if let Err(e) = open_default(path.as_os_str()) {
                // The export is still on disk in Downloads; no handler just
                // means the user can open it manually. Log, don't fail.
                tracing::warn!(error = %e, "export written but could not open it");
            }
            Ok(path)
        }
    }
}

/// Write a file into `dir`. Never overwrites an older one: picks the next free
/// name, `… (2).pdf`.
#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub fn write_new(dir: &Path, filename: &str, bytes: &[u8]) -> Result<PathBuf, SharerError> {
    std::fs::create_dir_all(dir).map_err(|_| SharerError::Failed)?;
    let (base, ext) = filename.rsplit_once('.').unwrap_or((filename, "bin"));
    let mut path = dir.join(filename);
    let mut n = 2u32;
    while path.exists() {
        path = dir.join(format!("{base} ({n}).{ext}"));
        n += 1;
    }
    std::fs::write(&path, bytes).map_err(|_| SharerError::Failed)?;
    Ok(path)
}

/// User-facing status text for an export failure (honest unavailable message
/// vs generic failure).
pub fn export_error_text(locale: &str, err: &SharerError) -> String {
    match err {
        SharerError::NotSupported => crate::i18n::t(locale, "export.unavailable"),
        other => format!("{}: {:?}", crate::i18n::t(locale, "export.failed"), other),
    }
}

impl Sharer for FileSharer {
    fn share(&self, _title: &str, bytes: &[u8], mime: &str) -> Result<(), SharerError> {
        self.share_to_file(bytes, mime).map(|_| ())
    }
}

/// Open a file or a link such as `mailto:` with the platform's default handler
/// (directly via Win32 `ShellExecuteW` on Windows, never invoking `cmd`).
#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub fn open_default(path: &std::ffi::OsStr) -> std::io::Result<()> {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::ffi::OsStrExt;
        const SW_SHOWNORMAL: i32 = 1;
        #[link(name = "shell32")]
        unsafe extern "system" {
            fn ShellExecuteW(
                hwnd: *mut std::ffi::c_void,
                lpOperation: *const u16,
                lpFile: *const u16,
                lpParameters: *const u16,
                lpDirectory: *const u16,
                nShowCmd: i32,
            ) -> isize;
        }
        let verb: Vec<u16> = "open\0".encode_utf16().collect();
        let file: Vec<u16> = path
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        // SAFETY: `verb` and `file` are valid NUL-terminated UTF-16 buffers
        // alive across the call; no command interpreter (`cmd`) is spawned.
        let res = unsafe {
            ShellExecuteW(
                std::ptr::null_mut(),
                verb.as_ptr(),
                file.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                SW_SHOWNORMAL,
            )
        };
        if res > 32 {
            Ok(())
        } else {
            Err(std::io::Error::new(
                std::io::ErrorKind::Other,
                format!("ShellExecuteW failed with code {res}"),
            ))
        }
    }
    #[cfg(target_os = "macos")]
    {
        Command::new("open").arg(path).status().map(|_| ())
    }
    #[cfg(target_os = "linux")]
    {
        Command::new("xdg-open").arg(path).status().map(|_| ())
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    {
        let _ = path;
        Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "no default file handler on this target",
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn export_format_reports_mime() {
        assert_eq!(ExportFormat::Json.mime(), "application/json");
        assert_eq!(
            ExportFormat::Excel.mime(),
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
        );
        // JSON is the sensible default (derived via `#[default]`).
        assert!(matches!(ExportFormat::default(), ExportFormat::Json));
    }

    #[test]
    fn file_sharer_writes_export_to_dir() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "suvea-share-{nanos}-{}-{}",
            std::process::id(),
            "writes"
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let sharer = FileSharer::new(&dir);
        let payload = b"suvea export payload";
        sharer
            .share("Süvea export", payload, "application/json")
            .expect("share should succeed");

        // Exactly one file was written, and it contains the exact bytes.
        let files: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .collect();
        assert_eq!(files.len(), 1, "expected one export file, got {files:?}");
        let written = std::fs::read(files[0].clone()).unwrap();
        assert_eq!(written, payload);
        let name = files[0].file_name().unwrap().to_string_lossy().to_string();
        assert!(name.starts_with("Suvea export 20"));
        assert!(name.ends_with(".json"));

        // A second export reports its path and never deletes the first one.
        let second = sharer
            .share_to_file(b"second payload", "application/json")
            .unwrap();
        assert!(second.exists());
        assert!(second.to_string_lossy().ends_with(" (2).json"));
        assert_ne!(second, files[0]);
        assert!(files[0].exists(), "old export must be kept");
        assert_eq!(std::fs::read(&second).unwrap(), b"second payload");
        let count = std::fs::read_dir(&dir).unwrap().count();
        assert_eq!(count, 2);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    fn downloads_path_sits_under_home() {
        let home = std::env::temp_dir().join("suvea-fake-home");
        assert_eq!(
            downloads_from_home(&home),
            home.join("Downloads")
        );
    }

    #[test]
    fn cleanup_removes_leftover_app_exports_and_unavailable_message_is_localized() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "suvea-share-mobile-{nanos}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        // Simulate leftovers from a previous run + normal app files.
        let leftover1 = dir.join("Suvea export 2026-12-27.json");
        let leftover2 = dir.join("Suvea export 2026-12-27 (2).xlsx");
        let leftover3 = dir.join("Suvea report 2026-12-28.pdf");
        let keep = dir.join("svea.loro");
        std::fs::write(&leftover3, b"old report").unwrap();
        std::fs::write(&leftover1, b"old json").unwrap();
        std::fs::write(&leftover2, b"old xlsx").unwrap();
        std::fs::write(&keep, b"real store").unwrap();

        let removed = cleanup_app_exports(&dir);
        assert_eq!(removed, 3);
        assert!(!leftover3.exists());
        assert!(!leftover1.exists());
        assert!(!leftover2.exists());
        assert!(keep.exists(), "cleanup must never touch non-export store files");

        // The copy of a chosen file goes with its folder, whatever its name.
        let picked = dir.join("WKFileUploadPanel-Ab12");
        std::fs::create_dir_all(&picked).unwrap();
        std::fs::write(picked.join("my cycle.json"), b"chosen").unwrap();
        let other = dir.join("WebKit");
        std::fs::create_dir_all(&other).unwrap();
        cleanup_picked_files(&dir);
        assert!(!picked.exists());
        assert!(other.exists() && keep.exists());

        let day = NaiveDate::from_ymd_opt(2026, 12, 7).unwrap();
        assert_eq!(
            export_filename("application/json", day),
            ("Suvea export 2026-12-07".to_string(), "json")
        );
        assert_eq!(export_filename(ExportFormat::Excel.mime(), day).1, "xlsx");

        // Unavailable export reports an honest localized message, never success.
        let en = export_error_text("en", &SharerError::NotSupported);
        let de = export_error_text("de", &SharerError::NotSupported);
        assert!(en.contains("not available"), "unexpected EN: {en}");
        assert!(de.contains("nicht verfügbar"), "unexpected DE: {de}");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    #[cfg(target_os = "windows")]
    fn windows_open_default_uses_shellexecutew_without_cmd() {
        // Calling open_default on a non-existent path returns an error directly
        // from ShellExecuteW without invoking cmd.exe or executing metacharacters.
        let missing = std::env::temp_dir().join(format!(
            "suvea-nonexistent-{}-&echo-nope.json",
            std::process::id()
        ));
        let err = open_default(missing.as_os_str()).unwrap_err();
        assert!(
            err.to_string().contains("ShellExecuteW"),
            "expected ShellExecuteW error, got: {err}"
        );
    }
}
