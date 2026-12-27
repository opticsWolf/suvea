//! Cross-platform clipboard: one [`copy_text`] for the UI, per-OS backends
//! behind it (same split as [`crate::notify`]: arboard on desktop, raw JNI
//! on Android, `UIPasteboard` on iOS).
//!
//! Only text copy is needed (the peer id on the Copy button); failures map
//! to the existing `sync.copied_failed` hint at the call site, so every
//! platform keeps working UI with no dead ends.

#[cfg(any(target_os = "windows", target_os = "macos", target_os = "linux"))]
pub fn copy_text(text: &str) -> Result<(), String> {
    let mut cb = arboard::Clipboard::new().map_err(|e| e.to_string())?;
    cb.set_text(text.to_string()).map_err(|e| e.to_string())
}

#[cfg(target_os = "android")]
pub fn copy_text(text: &str) -> Result<(), String> {
    crate::clipboard_android::copy(text)
}

#[cfg(target_os = "ios")]
pub fn copy_text(text: &str) -> Result<(), String> {
    crate::clipboard_ios::copy(text)
}

#[cfg(not(any(
    target_os = "windows",
    target_os = "macos",
    target_os = "linux",
    target_os = "android",
    target_os = "ios"
)))]
pub fn copy_text(_text: &str) -> Result<(), String> {
    Err("unsupported platform".to_string())
}
