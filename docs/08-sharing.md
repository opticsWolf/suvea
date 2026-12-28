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
     Tested on Windows; built and tests run on GitHub for macOS and Linux, and
     nobody has used the app there yet.
   - **Android (`export_android.rs`):** writes directly to the public
     `Downloads` folder via `MediaStore.Downloads` over JNI (Android 10 / API
     29+, no storage permission needed, nothing written to the app-private data
     folder). Returns `NotSupported` on older Android versions.
   - **iOS (`share_ios.rs`):** presents `UIActivityViewController` through
     `objc2` (save to Files, AirDrop, mail, and other targets). The unencrypted
     file lives in the app's temporary folder only while the sheet is open, and
     leftovers from a crash (`Suvea export ` and `Suvea report `) are removed on
     startup (`cleanup_app_exports`). For the import, iOS gives the page a copy
     of the chosen file. It is removed as soon as it has been read, and on
     startup (`cleanup_picked_files`). Needs iOS 16.2; built and used by
     automated tests in the iPhone and iPad simulator (export, import, update,
     camera question), never run on a real iPhone.

## The doctor's report

A PDF for a doctor, midwife or clinic, made from the card at the end of Insights
or from Settings, "Your data". It holds only what the user chose, no forecasts,
and for "This pregnancy" nothing from the days of the last period. It is written
in the language of the app; "More" offers the others. In German the report uses
two names matching the printed pages (`Zyklusbericht`, and in pregnancy
`Schwangerschaftsbericht`).

| Step | Code |
|---|---|
| Collect and count | `core::report` |
| Lay out on A4 pages, for the preview and the PDF alike | `ui/src/report.rs` |
| Write the PDF (`krilla`, `skrifa`), encrypt it if a password was set (AES-256, `lopdf`) | `ui/src/report_pdf.rs` |
| Choices and preview | `ui/src/ui/report.rs` |
| Save, share, email, call | `ui/src/send.rs` |

Süvea never sends or calls by itself:

- **Computers:** saves to `Downloads`. Email opens the mail program through
  `mailto:`; no system lets a program attach a file that way, so the user does.
- **Android:** saves to `Downloads`, or hands the file over with
  `Intent.ACTION_SEND` (`Passing` in `MainActivity.kt`). A `FileProvider` opens
  one cache folder for the chosen app. The file is removed at the next start or
  with the next report, because the other app may read it later. Not tried on a
  phone yet.
- **iPhone:** the share window, which also saves to Files, or Apple's mail window
  (`objc2-message-ui`) with the PDF attached (falling back to the share window
  when no mail account is set up). Not tried on a real iPhone yet.

The optional password needs at least 8 characters and encrypts both the PDF
content and its metadata with AES-256. The name on the report and the password
are never stored. In demo mode a report can be looked at but not passed on.

## Medical contacts

`core::contact` and `ui/contacts.rs`, Settings, "Medical contacts": practice,
midwife or clinic with name and, if wanted, phone and email (validated before
saving). They lie in the entries document, so they are encrypted and synced like
entries, and are part of an export. Notes that tell the user to get in touch at
once offer to call them (`tel:`). On computers, the phone number is also shown
next to the button. Süvea never sends or calls by itself.

---

← [8. Export](07-export.md) | → [10. Security](09-security.md) | ← [Index](README.md)
