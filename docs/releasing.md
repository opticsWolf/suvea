# Releasing

← [Specification Index](README.md)

Süvea builds and packages releases with GitHub Actions using
[`.github/workflows/release.yml`](../.github/workflows/release.yml). Routine
tests on Linux, Windows, and macOS plus the Android build check run in
[`.github/workflows/ci.yml`](../.github/workflows/ci.yml). Automated iPhone
and iPad simulator tests (entries, export, import, update, camera question;
needs iOS 16.2) run in
[`.github/workflows/ios.yml`](../.github/workflows/ios.yml). The app has never
run on a real iPhone, and nobody has used the macOS or Linux builds yet.

There is no store release and no download yet.

Release and signing jobs only run in the `opticsWolf/suvea` repository. All
release builds run without caches so every file comes from a clean build.

## How to make a release

1. Update `[workspace.package] version` in the root `Cargo.toml` and update
   `Cargo.lock` if needed.
2. Push the change to `main` and wait for CI to pass.
3. (Optional) Run a trial build. Either push to the `release-test` branch
   (which works even before `release.yml` is on the default branch) or start
   **Release** by hand from the Actions tab (`workflow_dispatch`, available
   once `release.yml` is on the default branch). Both upload every file as a
   workflow artifact and never create a GitHub release. If Android signing
   secrets are not set, the trial run signs the APK with a temporary key and
   adds `-test` to its file name.
4. Create and push a Git tag named `v<version>`, for example `v1.0.0`. The tag
   must match `v` plus `[workspace.package] version` in `Cargo.toml`, or the
   workflow stops early.
5. Wait for all platform jobs to finish. After every platform succeeds, the
   workflow creates a **draft** GitHub release with all files and `SHA256SUMS`.
6. Review the draft release, inspect the files, and publish it by hand. The
   workflow never publishes automatically.

## Version rules and Android `versionCode`

Allowed versions are `MAJOR.MINOR.PATCH` and `MAJOR.MINOR.PATCH-rc.N`, with
`MINOR` and `PATCH` below `100` and `N` below `99`. The workflow stops with an
error for any other format.

Because `dx 0.7.10` always writes `versionCode = 1` in its generated Gradle
project, the workflow computes `versionCode` and patches `app/build.gradle.kts`
before Gradle runs:

- Final release (`MAJOR.MINOR.PATCH`):
  `MAJOR * 1000000 + MINOR * 10000 + PATCH * 100 + 99` (for example, `1.0.0`
  gives `1000099`).
- Release candidate (`MAJOR.MINOR.PATCH-rc.N`):
  `MAJOR * 1000000 + MINOR * 10000 + PATCH * 100 + N` (for example,
  `1.0.0-rc.1` gives `1000001`, which is lower than `1.0.0` at `1000099`).

## Release files

All file names use ASCII `Suvea` with the version, operating system, and
processor. The displayed app name stays **Süvea**.

| File | Platform | Description |
|---|---|---|
| `Suvea-<version>-windows-x64-setup.exe` | Windows x64 | Per-user NSIS installer. See [Windows Installer](windows-installer.md). |
| `Suvea-<version>-windows-x64.zip` | Windows x64 | Archive with `suvea.exe`, `LICENSE.md`, and `THIRD-PARTY-LICENSES.md`. Requires the Microsoft Edge WebView2 Runtime, which only the installer adds automatically. Still stores entries under `%LOCALAPPDATA%\dev.suvea.app`, not inside the extracted folder. |
| `Suvea-<version>-macos-arm64.dmg` | macOS (Apple silicon) | Disk image with `Suvea.app`, an `Applications` link, `LICENSE.md`, and `THIRD-PARTY-LICENSES.md`. |
| `Suvea-<version>-macos-arm64.zip` | macOS (Apple silicon) | Archive with `Suvea.app`, `LICENSE.md`, and `THIRD-PARTY-LICENSES.md`. |
| `Suvea-<version>-macos-x64.dmg` | macOS (Intel) | Same disk image layout built for Intel Macs. |
| `Suvea-<version>-macos-x64.zip` | macOS (Intel) | Same archive layout built for Intel Macs. |
| `Suvea-<version>-linux-x64.tar.gz` | Linux x64 | Archive with the `suvea` program, `LICENSE.md`, and `THIRD-PARTY-LICENSES.md`. Built on `ubuntu-24.04`, so it needs at least the glibc version of Ubuntu 24.04 (for example Ubuntu 24.04 or newer, Debian 13 or newer, or Fedora 40 or newer) plus `libwebkit2gtk-4.1-0` (WebKitGTK 4.1) and GTK 3 (`libgtk-3-0`). Notifications go over D-Bus. |
| `Suvea-<version>-android-arm64.apk` | Android (arm64) | Signed release APK (`dev.suvea.app`, not debuggable, computed `versionCode`, icon and license files included). Trial runs without secrets produce `Suvea-<version>-android-arm64-test.apk`. |
| `Suvea-<version>-ios-arm64.ipa` | iPhone and iPad (arm64) | Device `.ipa` package (`aarch64-apple-ios`, minimum iOS `16.2` from `packages/ui/ios/finish-app.sh --min-os`). Without Apple signing secrets, it is named `Suvea-<version>-ios-arm64-unsigned.ipa`. |
| `SHA256SUMS` | All | SHA-256 checksums for every release file. |

macOS releases are built separately for Apple silicon (`arm64`) and Intel (`x64`)
because `dx 0.7.10` has no universal binary target or built-in `lipo` step.

`LICENSE.md` and `THIRD-PARTY-LICENSES.md` are included in the Windows `.zip`,
macOS `.dmg` and `.zip` (and inside `Suvea.app/Contents/Resources/`), Linux
`.tar.gz`, Android `.apk` assets, and iOS `.app`.

## Signing status without secrets

- **Windows:** Always unsigned for now. Windows SmartScreen may show a warning
  when starting the installer or `suvea.exe`.
- **Android:** Must always be signed with the same key, or updates cannot be
  installed over an older version. A tag release fails if the Android secrets
  are missing. A trial run (`release-test` push or `workflow_dispatch`) without
  secrets generates a throwaway key and names the file `*-test.apk`.
- **macOS:** Without Apple secrets, `Suvea.app` is signed ad hoc because Apple
  silicon refuses to launch unsigned programs. When a user opens an ad hoc
  signed app, macOS Gatekeeper warns that the developer cannot be verified. The
  user must allow it in System Settings under Privacy & Security, or remove the
  quarantine attribute manually.
- **iOS:** Without Apple secrets, the workflow produces an `.ipa` with
  `unsigned` in its file name. An unsigned `.ipa` cannot simply be installed on
  an iPhone or iPad; it has to be signed with the user's or developer's own
  Apple certificate and provisioning profile first.

## Required secrets

Add secrets in the GitHub repository under **Settings > Secrets and variables >
Actions**. Keep offline backups of every key and password.

### Android (required for tag releases)

| Secret | Value |
|---|---|
| `ANDROID_KEYSTORE_BASE64` | Base64-encoded release keystore file (PKCS12). |
| `ANDROID_KEYSTORE_PASSWORD` | Password for the keystore file. |
| `ANDROID_KEY_ALIAS` | Alias of the signing key inside the keystore. |
| `ANDROID_KEY_PASSWORD` | Password for the signing key (same value as `ANDROID_KEYSTORE_PASSWORD` for PKCS12 keystores). |

The certificate inside an APK is public and readable by anyone who downloads
the app. Because `keytool` asks for a certificate name, pass
`-dname "CN=opticsWolf"` so no personal name is embedded in the APK.

To create the keystore once on a trusted computer (omitting `-storetype` uses
the default PKCS12 format, where the key password and store password are the
same):

```bash
keytool -genkeypair -v -keystore suvea-release.p12 \
  -alias suvea -keyalg RSA -keysize 2048 -validity 10000 \
  -dname "CN=opticsWolf"
base64 -w 0 suvea-release.p12
```

On PowerShell, encode with:

```powershell
[Convert]::ToBase64String([IO.File]::ReadAllBytes("suvea-release.p12"))
```

Never lose or replace this keystore after the first release: Android blocks
updates signed with a different key.

### macOS (optional; Developer ID signing and notarization)

Note: Apple signing certificates show the legal name of the Apple Developer
account holder publicly in the signed app and installer metadata.

| Secret | Value |
|---|---|
| `APPLE_CERTIFICATE` | Base64-encoded `.p12` containing the **Developer ID Application** certificate and private key. |
| `APPLE_CERTIFICATE_PASSWORD` | Password protecting the `.p12` file. |
| `APPLE_API_KEY_ID` | App Store Connect API key ID (for notarization). |
| `APPLE_API_ISSUER_ID` | App Store Connect issuer ID (for notarization). |
| `APPLE_API_KEY_P8` | Base64-encoded `.p8` App Store Connect API key file (for notarization). |

Create a **Developer ID Application** certificate in the Apple Developer portal,
export it with its private key from Keychain Access as `.p12`, and Base64-encode
it. If only the certificate secrets are set, the workflow signs with Developer
ID without notarizing. If all five are set, it signs, notarizes, and staples
both `Suvea.app` and the `.dmg`.

### iOS (optional; device signing)

Note: Apple distribution certificates also show the legal name of the Apple
Developer account holder publicly in the signed app metadata.

| Secret | Value |
|---|---|
| `APPLE_IOS_CERTIFICATE` | Base64-encoded `.p12` containing the **Apple Distribution** (or **iPhone Distribution**) certificate and private key. |
| `APPLE_IOS_CERTIFICATE_PASSWORD` | Password protecting the `.p12` file. |
| `APPLE_IOS_PROVISIONING_PROFILE` | Base64-encoded `.mobileprovision` profile matching `dev.suvea.app` and the distribution certificate. |

Create an **Apple Distribution** certificate and a matching provisioning profile
for `dev.suvea.app` in the Apple Developer portal, export the certificate as
`.p12`, and Base64-encode both files. The workflow extracts entitlements from
the provisioning profile automatically and deletes temporary keychains and key
files in an `always()` cleanup step.
