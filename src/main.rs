#![cfg_attr(all(not(debug_assertions), windows), windows_subsystem = "windows")]
//! The Seekr window: the commands the UI calls, the tray icon and the window handling.
use seekr_engine::manager::{Bookmark, DriveStatus, Filter, Row, Seekr, Settings, SortKey};
use seekr_engine::query::Opts;
use seekr_engine::update::{self, UpdateInfo, Updater};
use std::sync::Arc;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{Emitter, Manager, State, WebviewUrl, WebviewWindowBuilder};

type Engine<'a> = State<'a, Arc<Seekr>>;

// Everything below that does real work is `async`, which makes Tauri run it on a worker thread
// instead of the thread that draws the window, so the window never freezes during a search.

#[tauri::command(async)]
fn search(window: tauri::Window, app: Engine, q: String, case: bool, path: bool, regex: bool, sort: String, desc: bool, filter: Filter) -> Result<usize, String> {
    let key = match sort.as_str() {
        "path" => SortKey::Path,
        "type" => SortKey::Type,
        "drive" => SortKey::Drive,
        "size" => SortKey::Size,
        "date" => SortKey::Date,
        _ => SortKey::Name,
    };
    app.search_filtered(window.label(), &q, Opts { case, path, regex }, key, desc, &filter)
}

#[tauri::command(async)]
fn rows(window: tauri::Window, app: Engine, start: usize, count: usize) -> Vec<Row> { app.rows(window.label(), start, count) }

#[tauri::command(async)]
fn statuses(app: Engine) -> Vec<DriveStatus> { app.statuses() }

#[tauri::command(async)]
fn set_drive_enabled(app: Engine, key: String, on: bool) { app.set_drive_enabled(&key, on) }

#[tauri::command(async)]
fn get_settings(app: Engine) -> Settings { app.settings.read().unwrap().clone() }

#[tauri::command(async)]
fn set_auto_include(app: Engine, on: bool) { app.set_auto_include(on) }

#[tauri::command(async)]
fn set_bookmarks(app: Engine, bookmarks: Vec<Bookmark>) {
    app.settings.write().unwrap().bookmarks = bookmarks;
    app.save_settings();
}

#[tauri::command(async)]
fn set_excluded(app: Engine, folders: Vec<String>) { app.set_excluded(folders) }

/// Opens the Windows folder picker. Returns None when the person cancels.
#[tauri::command(async)]
fn pick_folder(app: tauri::AppHandle) -> Option<String> {
    use tauri_plugin_dialog::DialogExt;
    app.dialog().file().blocking_pick_folder().map(|p| p.to_string())
}

#[tauri::command(async)]
fn rebuild_index(app: Engine) { app.rebuild() }

#[tauri::command(async)]
fn full_path(window: tauri::Window, app: Engine, row: usize) -> Option<String> { app.full_path(window.label(), row) }

#[tauri::command(async)]
fn error_details(app: tauri::AppHandle) -> String {
    let dir = app.path().app_data_dir().unwrap_or_default();
    seekr_engine::errorlog::details(&dir, update::VERSION, &seekr_engine::errorlog::private_names())
}

#[tauri::command(async)]
fn update_status(up: State<Arc<Updater>>) -> UpdateInfo { up.info() }

#[tauri::command(async)]
fn update_check(up: State<Arc<Updater>>) { up.check(); }

#[tauri::command(async)]
fn update_cancel(up: State<Arc<Updater>>) { up.cancel(); }

#[tauri::command(async)]
fn update_install(app: tauri::AppHandle, up: State<Arc<Updater>>, engine: Engine) {
    let engine = engine.inner().clone();
    // when the new version is in place: save the indexes and close this copy; the new copy starts itself
    up.install(move || {
        engine.shutdown();
        app.exit(0);
    });
}

#[tauri::command(async)]
fn full_paths(window: tauri::Window, app: Engine) -> Vec<String> { app.full_paths(window.label(), 200_000) }

#[tauri::command(async)]
fn new_window(app: tauri::AppHandle) { new_search_window(&app); }

#[tauri::command(async)]
fn exit_app(app: tauri::AppHandle, engine: Engine) {
    engine.shutdown();
    app.exit(0);
}

#[tauri::command(async)]
fn delete_rows(window: tauri::Window, app: Engine, rows: Vec<usize>) -> Result<usize, String> {
    let paths = app.paths_of(window.label(), &rows);
    if paths.is_empty() { return Err("Those items are no longer in the list".into()); }
    let result = trash::delete_all(&paths).map_err(|e| format!("Couldn't move to the Recycle Bin: {e}"));
    let gone: Vec<std::path::PathBuf> = paths.iter().map(std::path::PathBuf::from).collect();
    app.refresh_after_change(&gone);
    result.map(|_| paths.len())
}

#[tauri::command(async)]
fn rename_row(window: tauri::Window, app: Engine, row: usize, name: String) -> Result<(), String> {
    let name = name.trim().to_string();
    if name.is_empty() || name.ends_with('.') || name.chars().any(|c| "\\/:*?\"<>|".contains(c) || c.is_control()) {
        return Err("A name can't be empty or contain \\ / : * ? \" < > |".into());
    }
    let from = std::path::PathBuf::from(app.full_path(window.label(), row).ok_or("That item is no longer in the list")?);
    let to = from.with_file_name(&name);
    if to.exists() && !from.file_name().map_or(false, |f| f.to_string_lossy().eq_ignore_ascii_case(&name)) {
        return Err(format!("There is already an item called {name} in that folder."));
    }
    std::fs::rename(&from, &to).map_err(|e| format!("Couldn't rename: {e}"))?;
    app.refresh_after_change(&[from]);
    Ok(())
}

#[tauri::command(async)]
fn set_hotkey(app: tauri::AppHandle, engine: Engine, enabled: bool, combo: String) -> Result<(), String> {
    apply_hotkey(&app, enabled, &combo)?;
    {
        let mut s = engine.settings.write().unwrap();
        s.hotkey_enabled = enabled;
        s.hotkey = combo;
    }
    engine.save_settings();
    Ok(())
}

/// Registers (or removes) the key combination that shows Seekr from anywhere.
fn apply_hotkey(app: &tauri::AppHandle, enabled: bool, combo: &str) -> Result<(), String> {
    use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};
    let gs = app.global_shortcut();
    let _ = gs.unregister_all();
    if !enabled { return Ok(()); }
    let shortcut: Shortcut = combo.replace("Win", "Super").parse().map_err(|e| format!("That is not a shortcut Seekr can use ({e})."))?;
    gs.on_shortcut(shortcut, |app, _, ev| {
        if ev.state() == ShortcutState::Pressed {
            show_main(app);
            let _ = app.emit_to("main", "focus-search", ());
        }
    })
    .map_err(|_| "Windows would not give Seekr that shortcut. Another program may already use it. Try a different one.".to_string())
}

// This one deliberately runs on the window thread: Windows shell actions such as Properties and
// Open With need the COM setup that only that thread has, and they return at once.
#[tauri::command]
fn shell(window: tauri::Window, app: Engine, row: usize, verb: String) -> Result<(), String> {
    let path = app.full_path(window.label(), row).ok_or("That item is no longer in the list")?;
    shell_verb(&verb, &path)
}

#[cfg(windows)]
fn shell_verb(verb: &str, path: &str) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::process::CommandExt;
    use windows_sys::Win32::UI::Shell::{ShellExecuteExW, SHELLEXECUTEINFOW};
    let wide = |s: &str| -> Vec<u16> { std::ffi::OsStr::new(s).encode_wide().chain(Some(0)).collect() };
    if verb == "path" {
        return std::process::Command::new("explorer.exe")
            .raw_arg(format!("/select,\"{path}\""))
            .spawn()
            .map(|_| ())
            .map_err(|e| e.to_string());
    }
    let (file, verb_w) = (wide(path), wide(verb));
    let mut info: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
    info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
    info.fMask = if verb == "properties" { 0x0000_000C } else { 0 }; // SEE_MASK_INVOKEIDLIST
    info.lpVerb = verb_w.as_ptr();
    info.lpFile = file.as_ptr();
    info.nShow = 1; // SW_SHOWNORMAL
    if unsafe { ShellExecuteExW(&mut info) } == 0 { Err(format!("Windows could not {verb} this item")) } else { Ok(()) }
}

#[cfg(not(windows))]
fn shell_verb(_: &str, _: &str) -> Result<(), String> { Err("Windows only".into()) }

/// Opens another search window. It is made on its own thread so the tray or the window that asked never waits for it.
fn new_search_window(app: &tauri::AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis());
        let _ = WebviewWindowBuilder::new(&app, format!("search-{n}"), WebviewUrl::App("index.html".into()))
            .title("Seekr")
            .inner_size(1100.0, 680.0)
            .decorations(false)
            .build();
    });
}

fn show_main(app: &tauri::AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}

fn main() {
    // A freshly updated Seekr waits for the old copy to close, then removes it.
    let args: Vec<String> = std::env::args().collect();
    if let Some(pid) = args.iter().position(|a| a == "--wait-for").and_then(|i| args.get(i + 1)).and_then(|p| p.parse().ok()) {
        update::wait_for_exit(pid);
    }
    update::clean_old();
    tauri::Builder::default()
        // Only one Seekr at a time: starting it again just brings the window back.
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| show_main(app)))
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .plugin(tauri_plugin_dialog::init())
        .invoke_handler(tauri::generate_handler![
            search, rows, statuses, set_drive_enabled, get_settings, set_auto_include, set_bookmarks, set_excluded, pick_folder, rebuild_index, full_path, full_paths, update_status, error_details, update_check, update_cancel, update_install, new_window, exit_app, delete_rows, rename_row, set_hotkey, shell
        ])
        .setup(|app| {
            let data_dir = app.path().app_data_dir()?;
            std::panic::set_hook(Box::new(move |info| seekr_engine::errorlog::record(&data_dir, &format!("crash: {info}"))));
            let engine = Seekr::new(app.path().app_data_dir()?);
            engine.start();
            let (http_on, port) = {
                let s = engine.settings.read().unwrap();
                (s.http_enabled, s.http_port)
            };
            if http_on {
                let _ = seekr_engine::server::start(engine.clone(), port);
            }
            app.manage(engine.clone());
            {
                let (on, combo) = { let s = engine.settings.read().unwrap(); (s.hotkey_enabled, s.hotkey.clone()) };
                let _ = apply_hotkey(app.handle(), on, &combo);
            }
            let api = std::env::var("SEEKR_UPDATE_API").unwrap_or_else(|_| update::default_api());
            app.manage(Updater::new(app.path().app_data_dir()?.join("update"), api));

            let head = MenuItem::with_id(app, "head", "Seekr", false, None::<&str>)?;
            let menu = Menu::with_items(app, &[
                &head,
                &PredefinedMenuItem::separator(app)?,
                &MenuItem::with_id(app, "show", "Show Seekr", true, None::<&str>)?,
                &MenuItem::with_id(app, "new", "New Search Window", true, None::<&str>)?,
                &MenuItem::with_id(app, "bookmarks", "Bookmarks…", true, None::<&str>)?,
                &MenuItem::with_id(app, "options", "Options…", true, None::<&str>)?,
                &PredefinedMenuItem::separator(app)?,
                &MenuItem::with_id(app, "rebuild", "Rebuild Index", true, None::<&str>)?,
                &MenuItem::with_id(app, "exit", "Exit", true, None::<&str>)?,
            ])?;
            let for_menu = engine.clone();
            TrayIconBuilder::new()
                .icon(tauri::image::Image::from_bytes(include_bytes!("../icons/icon.png"))?)
                .tooltip("Seekr")
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_tray_icon_event(|tray, ev| {
                    if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = ev {
                        show_main(tray.app_handle());
                    }
                })
                .on_menu_event(move |app, ev| match ev.id.as_ref() {
                    "show" => show_main(app),
                    "new" => new_search_window(app),
                    "bookmarks" | "options" => {
                        show_main(app);
                        let _ = app.emit_to("main", "open-screen", ev.id.as_ref());
                    }
                    "rebuild" => { let e = for_menu.clone(); std::thread::spawn(move || e.rebuild()); }
                    "exit" => {
                        for_menu.shutdown();
                        app.exit(0);
                    }
                    _ => {}
                })
                .build(app)?;

            // keep the first line of the tray menu up to date
            std::thread::spawn(move || loop {
                let st = engine.statuses();
                let on: Vec<_> = st.iter().filter(|d| d.connected && d.state != "off").collect();
                let files: u64 = on.iter().map(|d| d.files).sum();
                let state = if on.iter().any(|d| d.state == "indexing") { "indexing" } else { "index live" };
                let _ = head.set_text(format!("Seekr · {} drives · {} files · {}", on.len(), files, state));
                std::thread::sleep(std::time::Duration::from_secs(2));
            });
            Ok(())
        })
        .on_window_event(|window, ev| match ev {
            // closing the main window keeps Seekr running in the tray; Exit in the tray menu quits
            tauri::WindowEvent::CloseRequested { api, .. } if window.label() == "main" => {
                api.prevent_close();
                let _ = window.hide();
            }
            tauri::WindowEvent::Destroyed => window.state::<Arc<Seekr>>().forget(window.label()),
            _ => {}
        })
        .run(tauri::generate_context!())
        .expect("error while running Seekr");
}
