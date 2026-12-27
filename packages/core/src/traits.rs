//! Platform-shim traits.
//!
//! `core` must stay free of GUI/platform I/O, so anything that touches the
//! OS — the share sheet, notifications — goes through these traits. Each
//! platform provides an implementation; the [`NoopSharer`] / [`NoopNotifer`]
//! defaults keep everything compiling until a backend is wired (see
//! `docs/02-architecture.md`).

use chrono::NaiveDateTime;

/// Hand bytes to the OS share sheet.
///
/// Implemented per platform: a Tauri/desktop channel, an Android `Intent`, or
/// an iOS `UIActivityViewController`.
pub trait Sharer {
    /// Share `bytes` titled `title` with MIME type `mime`.
    fn share(&self, title: &str, bytes: &[u8], mime: &str) -> Result<(), SharerError>;
}

/// Errors from a [`Sharer`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SharerError {
    /// No share backend is available on this platform/version.
    NotSupported,
    /// The OS rejected the share.
    Failed,
}

/// A [`Sharer`] that does nothing — the default when no platform backend is linked.
pub struct NoopSharer;

impl Sharer for NoopSharer {
    fn share(&self, _title: &str, _bytes: &[u8], _mime: &str) -> Result<(), SharerError> {
        // Later: return Err(SharerError::NotSupported) where no backend exists.
        Ok(())
    }
}

/// Show OS notifications and schedule reminders.
///
/// Backed by platform notification / scheduling APIs on each target.
pub trait Notifer {
    /// Show an immediate notification.
    fn notify(&self, title: &str, body: &str);

    /// Schedule a reminder for an upcoming event (e.g. next period).
    fn schedule_reminder(&self, title: &str, body: &str, at: NaiveDateTime);

    /// Cancel a previously scheduled reminder.
    fn cancel_reminder(&self, id: u64) {
        let _ = id;
    }
}

/// A [`Notifer`] that does nothing — the default when no backend is linked.
pub struct NoopNotifer;

impl Notifer for NoopNotifer {
    fn notify(&self, _title: &str, _body: &str) {}
    fn schedule_reminder(&self, _title: &str, _body: &str, _at: NaiveDateTime) {}
}
