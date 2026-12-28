# Seekr: how to work in this repo

Seekr is an installed Windows file-search app (Tauri 2 + Rust). Windows only. Installer only: never make a portable exe or zip.

## Run and test
- Build and test only on GitHub's Windows runner (`.github/workflows/build.yml`). Never on Morris's PC.
- Tests run on every pull request and on main. The installer, install test, screenshot and speed test run only for releases and for a hand-started test build (Actions > Run workflow, version left empty).
- Quick local check on Linux (engine only): install `libwebkit2gtk-4.1-dev libgtk-3-dev libayatana-appindicator3-dev librsvg2-dev libsoup-3.0-dev`, then `cargo check --release --tests --bins` and `cargo test --release --tests`.
- Pull requests that only change `docs/` or `*.md` skip the build.

## Release
- Only when Morris says "release". Change `RELEASE_VERSION` (one line, e.g. `1.1.1`) in a pull request. Merging it to main starts the build, which makes a DRAFT release in the public repo `offclmmt29/seekr-releases` (`Seekr-Setup.exe` + `.sha256`), using the secret `RELEASES_TOKEN`. The code repo is private. CI never publishes; Morris approves, then it is published by hand.
- Never replace a published release. Fix problems in a new, higher version.
- Never commit exe, zip or other build files. No `dist/`.

## Updates
- Settings > Check for Updates reads the latest published release over HTTPS, checks the SHA-256 checksum, backs up settings, installs, reopens. No signing keys. Update code is in `src/update.rs`; tests in `tests/update.rs`.

## Rules
- Never push to main. One change per pull request. Don't refactor unrelated code.
- No secrets or tokens in code, logs or the app.
- Design changes need Morris's approval; the approved look is `docs/seekr-mockup.html`.
- New ideas go on the "Later" list in PLAN.md.
- Decisions by Morris are in `docs/PLAN-AND-DECISIONS.md`.
