# Seekr: plan and decisions

## What it is
A Windows desktop file-search app in the style of Everything, with a new dark look and a mint accent. Very fast search is the top requirement. Every drive is indexed: NTFS and exFAT (USB drives, SD cards).

## Plan
- Engine: a compact in-memory index of names, searched in parallel; saved to disk and re-checked on start; live updates while running.
- Window: menu bar, search bar with Match Case / Match Path / Regex, filter bar, results list (Name, Type, Path, Drive, Size, Date Modified), status bar.
- Screens in the mockup: main window, right-click menu, Options (Indexes, General, Updates), Bookmarks manager, tray menu, delete confirmation, properties.
- Built and tested only on GitHub's Windows runner. Released from this repo.
- The HTTP search page exists but is off by default.

## Decisions by Morris
- No Linux build. Windows only, one standalone exe with no helper files.
- Updates: public GitHub releases of this repo. The user clicks to check; no automatic check box.
- Menus: only the items shown in the mockup, and each one must work.
- Settings menu instead of Help (no Help, no About).
- Type column beside Name (.mp4, .jpeg, Folder). Name no longer shows the extension.
- Media and documents rank first; system files and folders follow; nothing is hidden.
- Filter bar: All / Media / Documents / Folders, plus Size and Date.
- Name column width can be dragged.
- Global hotkey to show Seekr, default Ctrl+Alt+S, changeable in Options > General.
- Saved searches live in the Bookmarks menu.
- Delete asks for confirmation and sends to the Recycle Bin.
- Multi-select with Shift/Ctrl and the keyboard.
- Always give the exe as a downloadable file.
- Do nothing on Morris's PC or in his folders without asking.

## Needs approval before building
NTFS MFT/USN fast path, raw exFAT parsing, FTP.

## The look
Approved mockup: `docs/seekr-mockup.html` (the Claude artifact "Seekr - new look mockup"). Open it in a browser. It has a comment bar on top that is only for reviewing the mockup.
