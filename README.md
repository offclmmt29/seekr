# Seekr

Windows desktop file search. `core/` is the index + search engine (plain Rust, tested on Linux), `app/` is the Tauri window that uses the mockup's look.

Build (on Windows, with Rust and the WebView2 runtime): `cargo build -p seekr --release`.
Core tests and speed test: `cargo test --release`, `cargo run --release --bin seekr-cli -- synth 5000000 report`.
HTTP search page: off by default; set `"http_enabled": true` in `settings.json` (next to the saved indexes) to start it on 127.0.0.1:8080.

Windows exe without a separate DLL: the WebView2 loader is linked statically (patched copy in `vendor/webview2-com-sys`, with small stand-ins for the MSVC runtime symbols it needs). Cross-build from Linux: `cargo build -p seekr --release --target x86_64-pc-windows-gnu` (needs mingw-w64). The WebView2 runtime (preinstalled on Windows 10/11) is still required.
