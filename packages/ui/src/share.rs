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

use menstrual_core::traits::{Sharer, SharerError};

/// Filename prefix for temporary/exported files written by [`FileSharer`].
pub const EXPORT_FILE_PREFIX: &str = "svea_export_";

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

/// Build the sanitized export filename `<prefix><timestamp>_<safe>.<ext>`.
pub fn export_filename(title: &str, mime: &str, timestamp_nanos: u128) -> (String, &'static str) {
    let ext = if mime.starts_with("application/json") {
        "json"
    } else if mime.starts_with("application/vnd.ms-excel")
        || mime.starts_with("application/vnd.openxmlformats-officedocument.spreadsheetml.sheet")
    {
        "xlsx"
    } else {
        "bin"
    };
    let safe: String = title
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { '_' })
        .collect();
    (format!("{EXPORT_FILE_PREFIX}{timestamp_nanos}_{safe}"), ext)
}

fn now_nanos() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0)
}

/// Filename with extension for an export made now.
#[cfg(target_os = "ios")]
pub fn export_filename_now(title: &str, mime: &str) -> String {
    let (base, ext) = export_filename(title, mime, now_nanos());
    format!("{base}.{ext}")
}

/// Remove any leftover `svea_export_*` files from an app-private folder.
/// Called on mobile startup so unencrypted exports from older versions or
/// interrupted runs never linger in the app data directory. Never touches
/// non-export app files.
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
        if !name.starts_with(EXPORT_FILE_PREFIX) {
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
        title: &str,
        bytes: &[u8],
        mime: &str,
    ) -> Result<PathBuf, SharerError> {
        let (base, ext) = export_filename(title, mime, now_nanos());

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
            std::fs::create_dir_all(&self.dir).map_err(|_| SharerError::Failed)?;
            // Never overwrite or delete an older export: pick the next free name.
            let mut path = self.dir.join(format!("{base}.{ext}"));
            let mut n = 1u32;
            while path.exists() {
                path = self.dir.join(format!("{base}_{n}.{ext}"));
                n += 1;
            }
            std::fs::write(&path, bytes).map_err(|_| SharerError::Failed)?;

            #[cfg(not(test))]
            if let Err(e) = open_default(&path) {
                // The export is still on disk in Downloads; no handler just
                // means the user can open it manually. Log, don't fail.
                tracing::warn!(error = %e, "export written but could not open it");
            }
            Ok(path)
        }
    }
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
    fn share(&self, title: &str, bytes: &[u8], mime: &str) -> Result<(), SharerError> {
        self.share_to_file(title, bytes, mime).map(|_| ())
    }
}

/// Open `path` with the platform's default handler (directly via Win32
/// `ShellExecuteW` on Windows — never invoking `cmd`).
#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn open_default(path: &Path) -> std::io::Result<()> {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::ffi::OsStrExt;
        const SW_SHOWNORMAL: i32 = 1;
        #[link(name = "shell32")]
        extern "system" {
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
            .as_os_str()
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
        // The filename is derived from the (sanitized) title + a timestamp,
        // with the extension chosen from the MIME type (JSON → .json).
        let name = files[0].file_name().unwrap().to_string_lossy().to_string();
        assert!(name.starts_with("svea_export_"));
        assert!(name.contains("Süvea_export"));
        assert!(name.ends_with(".json"));

        // A second export reports its path and never deletes the first one.
        let second = sharer
            .share_to_file("Second export", b"second payload", "application/json")
            .unwrap();
        assert!(second.exists());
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
        let leftover1 = dir.join("svea_export_123_Süvea_export.json");
        let leftover2 = dir.join("svea_export_456_Süvea_export.xlsx");
        let keep = dir.join("svea.loro");
        std::fs::write(&leftover1, b"old json").unwrap();
        std::fs::write(&leftover2, b"old xlsx").unwrap();
        std::fs::write(&keep, b"real store").unwrap();

        let removed = cleanup_app_exports(&dir);
        assert_eq!(removed, 2);
        assert!(!leftover1.exists());
        assert!(!leftover2.exists());
        assert!(keep.exists(), "cleanup must never touch non-export store files");

        // Filename builder sanitizes title and chooses extension from MIME.
        let (base, ext) = export_filename("Süvea export!", "application/json", 42);
        assert_eq!(base, "svea_export_42_Süvea_export_");
        assert_eq!(ext, "json");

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
        let err = open_default(&missing).unwrap_err();
        assert!(
            err.to_string().contains("ShellExecuteW"),
            "expected ShellExecuteW error, got: {err}"
        );
    }
}
