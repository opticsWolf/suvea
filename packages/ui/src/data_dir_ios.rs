//! Where the entries live on iPhone and iPad, and keeping them out of backups.

use std::path::{Path, PathBuf};

use objc2_foundation::{NSHomeDirectory, NSNumber, NSString, NSURLIsExcludedFromBackupKey, NSURL};

/// The app's own folder. Only its subfolders may be written to, and it stays
/// when the app is updated, unlike the folder of the program.
pub fn home() -> PathBuf {
    PathBuf::from(NSHomeDirectory().to_string())
}

/// Keep `dir` and everything in it out of iCloud and computer backups.
/// Failures only log: the entries are encrypted under a key that never leaves
/// this device.
pub fn exclude_from_backup(dir: &Path) {
    let Some(path) = dir.to_str() else {
        return;
    };
    let url = NSURL::fileURLWithPath(&NSString::from_str(path));
    let yes = NSNumber::new_bool(true);
    // SAFETY: the key is documented to take a boolean NSNumber.
    let done = unsafe {
        url.setResourceValue_forKey_error(Some(yes.as_ref()), NSURLIsExcludedFromBackupKey)
    };
    if let Err(e) = done {
        tracing::warn!(error = %e, "could not keep the entries out of backups");
    }
}
