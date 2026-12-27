# Seekr

A Windows file search app: very fast search over every connected drive (NTFS and exFAT), with a dark mint look.

- `seekr.exe` is one standalone program. It needs the WebView2 runtime that Windows 10 and 11 already include.
- `src/` holds the engine (index, search, scanning, saved indexes, live updates, drives, updater), the window and a command-line tool (`seekr-cli`). `frontend/` is the window's look.
- The HTTP search page is off by default. To switch it on set `"http_enabled": true` in `settings.json` (in `%APPDATA%\app.seekr.desktop`).
- The approved look is in [`docs/seekr-mockup.html`](docs/seekr-mockup.html) (open it in a browser, it is clickable). The plan and decisions are in [`docs/PLAN-AND-DECISIONS.md`](docs/PLAN-AND-DECISIONS.md).

## Build and release

The app is built only on GitHub's Windows runner (MSVC). The exe is never built on Linux.

1. Push to `main`. The workflow `.github/workflows/build.yml` runs.
2. It runs the tests, builds, checks the exe has no extra DLL, and runs a speed test on `C:\Windows`.
3. It starts the app for 40 seconds, takes a screenshot, and checks that a second start leaves one process.
4. It commits the result to `dist/` (message ends with `[skip ci]`).
5. It publishes a release `v1.0.<run number>` with three files: `seekr.exe`, `seekr.zip`, `seekr.exe.sha256`.

A commit whose message contains `[skip ci]` (for example docs only) builds nothing and makes no release.

Local checks on Linux work for the engine and tests: install `libwebkit2gtk-4.1-dev libgtk-3-dev libayatana-appindicator3-dev librsvg2-dev libsoup-3.0-dev`, then `cargo check --release --tests --bins` and `cargo test --release --tests`.

## Updates inside the app

Settings > Check for Updates (also Tools > Check for Updates, and Options > Updates). Nothing is checked automatically; the user clicks.

- It reads the latest release of this repo (`offclmmt29/seekr`). The repo must be public for this to work.
- It downloads `seekr.exe` and checks the size, the `MZ` header and the SHA-256 from `seekr.exe.sha256`. The hash comes from the same release, so it proves the download is intact, not who made it.
- To install, the running exe is renamed to `seekr.exe.old`, the new one is copied in (rolled back on failure), and the new copy starts with `--wait-for <pid>`, waits for the old one to exit, then deletes the `.old` file.
- The index and settings in `%APPDATA%\app.seekr.desktop` are kept.
- Closing the window hides Seekr in the tray. If an old copy is still in the tray, a newly started exe just wakes it. Use the tray icon > Exit before starting a new exe by hand.

## Not tested by hand yet

The workflow tests the engine and the updater on real Windows/NTFS, and starts the app. These have not been tried by hand on a real PC:

- the tray icon, and registering the global hotkey (default Ctrl+Alt+S) in Windows
- Rename, Delete (Recycle Bin), Open and Open containing folder on real files
- exFAT and USB drives
- a real in-app update install from a published release

Known limits: the percentage in the scan status shows only when a saved index exists (blank on the first scan of a new drive); the total size of a multi-selection shows only when all rows are loaded; the selection clears when a live refresh changes the result count; the mockup's Sort field in the Bookmarks manager is not built; `dm:` dates use UTC days; the window's content security policy is not set yet.

Not built, and needs approval first: the NTFS MFT/USN fast path, raw exFAT parsing, FTP.
