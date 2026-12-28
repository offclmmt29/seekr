# Seekr

A Windows file search app: very fast search over every connected drive (NTFS and exFAT), with a dark mint look.

- Seekr is an installed app: a Windows installer (`Seekr-Setup.exe`) puts it in the Start menu and in Settings > Apps, and it needs nothing else installed (the WebView2 runtime is bundled in the installer). There is no portable exe or zip, by design.
- `src/` holds the engine (index, search, scanning, saved indexes, live updates, drives, updater), the window and a command-line tool (`seekr-cli`). `frontend/` is the window's look.
- The HTTP search page is off by default. To switch it on set `"http_enabled": true` in `settings.json` (in `%APPDATA%\app.seekr.desktop`).
- The approved look is in [`docs/seekr-mockup.html`](docs/seekr-mockup.html) (open it in a browser, it is clickable). The plan and decisions are in [`docs/PLAN-AND-DECISIONS.md`](docs/PLAN-AND-DECISIONS.md).

## Build and release

The app is built only on GitHub's Windows runner (MSVC). The exe is never built on Linux.

1. Open a pull request. The workflow `.github/workflows/build.yml` runs the tests, builds the app and installer, checks the app has no extra DLL, runs a speed test on `C:\Windows`, starts the app for 40 seconds with a screenshot, and checks that a second start leaves one process.
2. The build files are an Actions artifact only. Nothing is committed to the repo and nothing is published.
3. Releases are made only when Morris says "release". The usual way: a pull request that changes the file `RELEASE_VERSION` (one line, for example `1.1.0`). When it is merged to `main`, the build starts by itself, runs its own tests, and makes the DRAFT release. A release build with no valid version stops right away with a `RELEASE ERROR`. Two other ways run the same checks: push a tag such as `v1.1.0` (the Builder session can't push tags), or Actions > Run workflow with a version typed in. A draft release creates its tag only when it is published.
4. A release build refuses to run unless the commit is on `main`, its tests passed, the tag has no release yet. It then tests, builds the installer, installs it on the runner (checks the Start menu entry and the Settings > Apps entry, runs the installed app, uninstalls it and checks nothing is left), writes the installer's SHA-256 checksum, checks that Check for Updates can reach GitHub, and creates a **draft** release with only `Seekr-Setup.exe` and `Seekr-Setup.exe.sha256`. The notes list what changed and what was tested, with numbers.
5. CI never publishes. Morris approves the draft and publishes it by hand. A published release is never replaced; a problem is fixed in a new, higher version.

Local checks on Linux work for the engine and tests: install `libwebkit2gtk-4.1-dev libgtk-3-dev libayatana-appindicator3-dev librsvg2-dev libsoup-3.0-dev`, then `cargo check --release --tests --bins` and `cargo test --release --tests`.

## Updates inside the app

Settings > Check for Updates (also Options > Updates). Nothing is checked automatically; the user clicks.

- It reads the latest published release of the public releases repository (`offclmmt29/seekr-releases`, which holds only the released installers) from `api.github.com` and downloads `Seekr-Setup.exe` and `Seekr-Setup.exe.sha256` from `https://github.com/offclmmt29/seekr-releases/releases/download/` only, always over HTTPS. A release that points anywhere else is not trusted.
- The installer is installed only if its SHA-256 matches the published checksum. On a mismatch, a missing checksum file, or a file that is not a Windows program, nothing is installed and the current version keeps working. The checksum comes from the same release, so it proves the download is complete and unchanged, not who made it; there is no signing.
- Before installing, the settings (saved searches and options, the `.json` files) are copied to `%APPDATA%\app.seekr.desktop\backup\` (the last 3 backups are kept). The search index is not backed up; it is rebuilt.
- The installer then runs silently over the installed app and Seekr starts again. If anything fails before the installer starts (download, checksum, backup), the current version is untouched and the error is shown.
- The index and settings in `%APPDATA%\app.seekr.desktop` are kept.
- Closing the window hides Seekr in the tray. Use the tray icon > Exit to close it completely.

## Not tested by hand yet

The workflow tests the engine and the updater on real Windows/NTFS, and starts the app. These have not been tried by hand on a real PC:

- the tray icon, and registering the global hotkey (default Ctrl+Alt+S) in Windows
- Rename, Delete (Recycle Bin), Open and Open containing folder on real files
- exFAT and USB drives
- a real in-app update install from a published release

Known limits: the percentage in the scan status shows only when a saved index exists (blank on the first scan of a new drive); the total size of a multi-selection shows only when all rows are loaded; the selection clears when a live refresh changes the result count; the mockup's Sort field in the Bookmarks manager is not built; `dm:` dates use UTC days; the window's content security policy is not set yet.

Not built, and needs approval first: the NTFS MFT/USN fast path, raw exFAT parsing, FTP.
