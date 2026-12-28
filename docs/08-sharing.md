# 9. Sharing and Exporting Files

← [Specification Index](README.md)

There is no single cross-platform file-sharing API in Rust covering desktop,
Android, and iOS. Süvea isolates platform differences behind one core trait:

1. `menstrual-core` builds the export bytes (JSON or `.xlsx`) and MIME type.
2. `menstrual_core::traits::Sharer` defines the shared interface:

   ```rust
   pub trait Sharer {
       fn share(&self, title: &str, bytes: &[u8], mime: &str) -> Result<(), SharerError>;
   }
   ```

3. Per-platform delivery in `packages/ui/src/`:
   - **Desktop (`share.rs`, `FileSharer`):** writes the export to the user's
     `Downloads` folder as `Suvea export <date>.json` or `.xlsx`, on every
     system (picking a free filename without overwriting older
     exports) and opens it with the OS default handler (Win32 `ShellExecuteW`
     on Windows without invoking `cmd`; `open` on macOS; `xdg-open` on Linux).
     Tested on Windows; untested on macOS and Linux.
   - **Android (`export_android.rs`):** writes directly to the public
     `Downloads` folder via `MediaStore.Downloads` over JNI (Android 10 / API
     29+, no storage permission needed, nothing written to the app-private data
     folder). Returns `NotSupported` on older Android versions. A native share
     sheet (`Intent.ACTION_SEND` via `FileProvider`) is not built yet.
   - **iOS (`share_ios.rs`):** presents `UIActivityViewController` through
     `objc2` (save to Files, AirDrop, mail, and other targets). The unencrypted
     file lives in the app's temporary folder only while the sheet is open, and
     leftovers from a crash are removed on startup (`cleanup_app_exports`).
     For the import, iOS gives the page a copy of the chosen file. It is removed
     as soon as it has been read, and on startup (`cleanup_picked_files`).
     Written and type-checked, not tested on an iPhone yet.

---

← [8. Export](07-export.md) | → [10. Security](09-security.md) | ← [Index](README.md)
