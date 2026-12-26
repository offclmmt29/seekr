# Seekr

A Windows file search app: very fast search over every connected drive (NTFS and exFAT), with a dark mint look.

- Built and tested on GitHub's Windows runners (see `.github/workflows/build.yml`).
- `seekr.exe` is one standalone program. It needs the WebView2 runtime that Windows 10 and 11 already include.
- `src/` holds the engine (index, search, scanning, saved indexes, live updates, drives), the window and a command-line tool (`seekr-cli`). `frontend/` is the window's look.
- The HTTP search page is off by default. To switch it on set `"http_enabled": true` in `settings.json` (in `%APPDATA%\app.seekr.desktop`).
