#![cfg_attr(all(not(debug_assertions), windows), windows_subsystem = "windows")]
use seekr_core::manager::{Bookmark, DriveStatus, Row, Seekr, Settings, SortKey};
use seekr_core::query::Opts;
use std::sync::Arc;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{Emitter, Manager, State, WebviewUrl, WebviewWindowBuilder};


#[tauri::command]
fn search(app: State<'_, Arc<Seekr>>, q: String, case: bool, path: bool, regex: bool, sort: String, desc: bool) -> Result<usize, String> {
    let key = match sort.as_str() { "path" => SortKey::Path, "drive" => SortKey::Drive, "size" => SortKey::Size, "date" => SortKey::Date, _ => SortKey::Name };
    app.search(&q, Opts { case, path, regex }, key, desc)
}
#[tauri::command]
fn rows(app: State<'_, Arc<Seekr>>, start: usize, count: usize) -> Vec<Row> { app.rows(start, count) }
#[tauri::command]
fn statuses(app: State<'_, Arc<Seekr>>) -> Vec<DriveStatus> { app.statuses() }
#[tauri::command]
fn set_drive_enabled(app: State<'_, Arc<Seekr>>, key: String, on: bool) { app.set_drive_enabled(&key, on) }
#[tauri::command]
fn get_settings(app: State<'_, Arc<Seekr>>) -> Settings { app.settings.read().unwrap().clone() }
#[tauri::command]
fn set_auto_include(app: State<'_, Arc<Seekr>>, on: bool) { app.settings.write().unwrap().auto_include = on; app.save_settings(); app.refresh_drives(); }
#[tauri::command]
fn set_bookmarks(app: State<'_, Arc<Seekr>>, bookmarks: Vec<Bookmark>) { app.settings.write().unwrap().bookmarks = bookmarks; app.save_settings(); }
#[tauri::command]
fn rebuild_index(app: State<'_, Arc<Seekr>>) { app.rebuild(); }
#[tauri::command]
fn full_path(app: State<'_, Arc<Seekr>>, row: usize) -> Option<String> { app.full_path_of(row) }
#[tauri::command]
fn delete_row(app: State<'_, Arc<Seekr>>, row: usize) -> Result<(), String> {
    let p = app.full_path_of(row).ok_or("That item is no longer in the index")?;
    trash::delete(p).map_err(|e| e.to_string())
}
#[tauri::command]
fn shell(app: State<'_, Arc<Seekr>>, row: usize, verb: String) -> Result<(), String> {
    let p = app.full_path_of(row).ok_or("That item is no longer in the index")?;
    shell_impl(&verb, &p)
}

#[cfg(windows)]
fn shell_impl(verb: &str, path: &str) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::process::CommandExt;
    let w = |s: &str| -> Vec<u16> { std::ffi::OsStr::new(s).encode_wide().chain(Some(0)).collect() };
    if verb == "path" {
        return std::process::Command::new("explorer.exe").raw_arg(format!("/select,\"{path}\"")).spawn().map(|_| ()).map_err(|e| e.to_string());
    }
    use windows_sys::Win32::UI::Shell::{ShellExecuteExW, SHELLEXECUTEINFOW};
    let (file, v) = (w(path), w(verb));
    let mut info: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
    info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
    info.fMask = if verb == "properties" { 0x0000000C } else { 0 }; // SEE_MASK_INVOKEIDLIST
    info.lpVerb = v.as_ptr();
    info.lpFile = file.as_ptr();
    info.nShow = 1; // SW_SHOWNORMAL
    if unsafe { ShellExecuteExW(&mut info) } == 0 { Err(format!("Windows could not {verb} this item")) } else { Ok(()) }
}
#[cfg(not(windows))]
fn shell_impl(verb: &str, path: &str) -> Result<(), String> {
    let target = if verb == "path" { std::path::Path::new(path).parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default() } else { path.to_string() };
    std::process::Command::new("xdg-open").arg(target).spawn().map(|_| ()).map_err(|e| format!("{verb}: {e} (development fallback; the real actions are Windows-only)"))
}

fn show_main(app: &tauri::AppHandle) {
    if let Some(w) = app.get_webview_window("main") { let _ = w.show(); let _ = w.unminimize(); let _ = w.set_focus(); }
}

fn main() {
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![search, rows, statuses, set_drive_enabled, get_settings, set_auto_include, set_bookmarks, rebuild_index, full_path, delete_row, shell])
        .setup(|app| {
            let dir = app.path().app_data_dir()?;
            let seekr = Seekr::new(dir);
            seekr.start();
            if seekr.settings.read().unwrap().http_enabled {
                let port = seekr.settings.read().unwrap().http_port;
                let _ = seekr_core::server::start(seekr.clone(), port);
            }
            app.manage(seekr.clone());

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
            let s2 = seekr.clone();
            TrayIconBuilder::new()
                .icon(tauri::image::Image::from_bytes(include_bytes!("../icons/icon.png"))?)
                .tooltip("Seekr")
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_tray_icon_event(|t, ev| {
                    if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = ev { show_main(t.app_handle()); }
                })
                .on_menu_event(move |app, ev| match ev.id.as_ref() {
                    "show" => show_main(app),
                    "new" => {
                        let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
                        let _ = WebviewWindowBuilder::new(app, format!("search-{n}"), WebviewUrl::App("index.html".into()))
                            .title("Seekr").inner_size(1100.0, 680.0).decorations(false).build();
                    }
                    "bookmarks" | "options" => { show_main(app); let _ = app.emit_to("main", "open-screen", ev.id.as_ref()); }
                    "rebuild" => s2.rebuild(),
                    "exit" => { s2.shutdown(); app.exit(0); }
                    _ => {}
                })
                .build(app)?;
            let s3 = seekr.clone();
            std::thread::spawn(move || loop {
                let st = s3.statuses();
                let on: Vec<_> = st.iter().filter(|d| d.connected && d.state != "off").collect();
                let files: u64 = on.iter().map(|d| d.files).sum();
                let state = if on.iter().any(|d| d.state == "indexing") { "indexing" } else { "index live" };
                let _ = head.set_text(format!("Seekr · {} drives · {} files · {}", on.len(), files, state));
                std::thread::sleep(std::time::Duration::from_secs(2));
            });
            Ok(())
        })
        .on_window_event(|w, ev| {
            // closing the main window keeps Seekr running in the tray; Exit in the tray menu quits
            if let tauri::WindowEvent::CloseRequested { api, .. } = ev {
                if w.label() == "main" { api.prevent_close(); let _ = w.hide(); }
            }
        })
        .run(tauri::generate_context!())
        .expect("error while running Seekr");
}
