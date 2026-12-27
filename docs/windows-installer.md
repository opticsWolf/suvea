# Windows Installer

← [Specification Index](README.md)

Süvea uses `dx bundle` (Dioxus 0.7.10) to build a per-user Windows NSIS installer (`.exe`), configured in [`packages/ui/Dioxus.toml`](../packages/ui/Dioxus.toml).

## Build command

Run from `packages/ui`:

```powershell
cd packages/ui
dx bundle --platform windows --package-types nsis --release
```

On the first run, `dx` downloads the NSIS tools from their official source if they are not already cached. No other tools need to be installed.

The resulting installer is placed at:

```text
target/dx/suvea/bundle/windows/nsis/Suvea_<version>_x64-setup.exe
```

(Unsigned. The setup filename uses ASCII `Suvea` because `dx 0.7.10` sanitizes the bundle filename.)

## What the installer does

- **Per-user install (no admin prompt):** Always installs into `%LOCALAPPDATA%\Programs\Suvea` (there is no folder chooser, and `/D=` is ignored) using the custom UTF-8 BOM template [`packages/ui/nsis/installer.nsi`](../packages/ui/nsis/installer.nsi).
- **Start menu + optional desktop icon:** Creates `Süvea\Süvea.lnk` and `Süvea\Uninstall Süvea.lnk` in the Start menu, plus an entry in Windows **Installed apps** with display name **Süvea**, the crate version, and the app icon. The finish page offers **Start Süvea** and an unticked-by-default **Create desktop icon** checkbox in the installer's language; silent installs create no desktop icon, and reinstalling over an older version leaves any existing desktop icon as it is.
- **Reminders identity:** Registers `HKCU\Software\Classes\AppUserModelId\dev.suvea.app` (`DisplayName` = **Süvea**, `IconUri` = `$INSTDIR\suvea.ico`) so Windows toast reminders show under **Süvea** instead of "Windows PowerShell".
- **Running-app check:** Before installing, updating, or uninstalling, checks whether `suvea.exe` in `%LOCALAPPDATA%\Programs\Suvea` can be opened for writing. If Süvea is running, interactive mode prompts to close it and retry; silent mode exits with code `1` without killing the app.
- **UTF-8 display names:** Because `packages/ui/nsis/installer.nsi` starts with a UTF-8 BOM, `"Süvea"` preserves its `ü` everywhere including the setup executable's own VersionInfo, the UI, Start menu, Installed apps, and `AppUserModelId`.
- **Languages:** Bundles English, German, Italian, Spanish, French, Turkish, and Russian, selecting automatically from the Windows UI language.
- **WebView2:** Checks Microsoft's documented Evergreen WebView2 Runtime registry keys (`pv` under `{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}` machine-wide and per-user) and runs the Microsoft bootstrapper (`MicrosoftEdgeWebview2Setup.exe /silent /install`) only if no runtime is installed. If that fails, the installer informs the user.
- **Runtime:** Built with `+crt-static` for `x86_64-pc-windows-msvc` (see [`.cargo/config.toml`](../.cargo/config.toml)), so `suvea.exe` does not import `VCRUNTIME140.dll` or `api-ms-win-crt-*`.
- **No signing, auto-update, or telemetry.**

## Where entries and WebView data are stored

Both are stored outside the install folder under `%LOCALAPPDATA%\dev.suvea.app`:

- Entries, lock metadata, and preferences: `%LOCALAPPDATA%\dev.suvea.app\svea_data`
- WebView2 profile data: `%LOCALAPPDATA%\dev.suvea.app\webview`

If `LOCALAPPDATA` is missing or the folder cannot be used, Süvea shows the "cannot open data" screen instead of writing elsewhere.

A per-data-folder single-instance guard prevents two copies from opening the same `svea_data` folder at once and overwriting each other's entries; a second start brings the existing window to the front and exits.

## Updating and uninstalling

- **Installing over an older version** replaces `suvea.exe`, `suvea.ico`, and `uninstall.exe` and leaves `%LOCALAPPDATA%\dev.suvea.app\svea_data` untouched.
- **Uninstalling** deletes only the files and shortcuts the installer created (`suvea.exe`, `suvea.ico`, `uninstall.exe`, `Süvea\Süvea.lnk`, `Süvea\Uninstall Süvea.lnk`, and `$DESKTOP\Süvea.lnk` if present), removes the folders with `RMDir` (never `RMDir /r`), removes the Installed apps and `AppUserModelId` registry keys, and **keeps `%LOCALAPPDATA%\dev.suvea.app\svea_data`**. Any unrelated file inside `%LOCALAPPDATA%\Programs\Suvea` is left untouched.
