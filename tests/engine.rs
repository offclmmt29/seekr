use seekr_engine::drives::DriveInfo;
use seekr_engine::index::DriveIndex;
use seekr_engine::manager::{Seekr, SortKey};
use seekr_engine::query::{Opts, Query};
use seekr_engine::{scan, server, store};
use std::fs;
use std::io::{Read, Write};
use std::path::Path;
use std::time::Duration;

fn make(root: &Path, files: &[&str]) {
    for f in files {
        let p = root.join(f);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, vec![b'x'; 100]).unwrap();
    }
}

fn found(idx: &DriveIndex, q: &str, o: Opts) -> Vec<String> {
    let mut v: Vec<String> = Query::parse(q, o).unwrap().run(idx).iter().map(|&i| idx.name(i).to_string()).collect();
    v.sort();
    v
}

fn drive(root: &Path, key: &str, fs: &str) -> DriveInfo {
    DriveInfo { key: key.into(), id: key.into(), root: root.to_path_buf(), fs: fs.into(), removable: true, label: "T".into(), total_bytes: 0 }
}

fn search(app: &Seekr, owner: &str, q: &str) -> usize {
    app.search(owner, q, Opts::default(), SortKey::Name, false).unwrap()
}

fn wait_for(mut f: impl FnMut() -> bool) -> bool {
    (0..100).any(|_| {
        if f() { return true; }
        std::thread::sleep(Duration::from_millis(100));
        false
    })
}

#[test]
fn search_syntax() {
    let t = tempfile::tempdir().unwrap();
    make(t.path(), &["a/Report-Final.PDF", "a/report-draft.docx", "b/invoice.pdf", "b/deep/Ünïcode-RAPPORT.txt", "b/notes.txt"]);
    let idx = scan::scan_new(t.path(), &t.path().to_string_lossy());
    let o = Opts::default();
    assert_eq!(found(&idx, "report", o), ["Report-Final.PDF", "report-draft.docx"]);
    assert_eq!(found(&idx, "report .pdf", o), ["Report-Final.PDF"]);
    assert_eq!(found(&idx, "report", Opts { case: true, ..o }), ["report-draft.docx"]);
    assert_eq!(found(&idx, "rep*pdf", o), ["Report-Final.PDF"]);
    assert_eq!(found(&idx, "ext:pdf", o), ["Report-Final.PDF", "invoice.pdf"]);
    assert_eq!(found(&idx, "report|invoice !draft", o), ["Report-Final.PDF", "invoice.pdf"]);
    assert_eq!(found(&idx, "ünïcode", o), ["Ünïcode-RAPPORT.txt"]);
    assert_eq!(found(&idx, "folder:", o).len(), 3);
    assert_eq!(found(&idx, "^notes\\.txt$", Opts { regex: true, ..o }), ["notes.txt"]);
    assert_eq!(found(&idx, "size:>50 ext:txt", o).len(), 2);
    assert!(found(&idx, "size:>1kb", o).is_empty());
    assert_eq!(found(&idx, "b/deep txt", o), ["Ünïcode-RAPPORT.txt"]);
    assert_eq!(found(&idx, "b\\deep txt", o), ["Ünïcode-RAPPORT.txt"]);
    assert_eq!(found(&idx, "deep", Opts { path: true, ..o }).len(), 2);
    assert_eq!(found(&idx, "dm:>2020-01-01 notes", o), ["notes.txt"]);
    assert!(found(&idx, "dm:<2020-01-01", o).is_empty());
    assert!(Query::parse("size:>zz", o).is_err());
    assert!(Query::parse("(", Opts { regex: true, ..o }).is_err());
}

#[test]
fn saved_index_and_quick_recheck() {
    let t = tempfile::tempdir().unwrap();
    let r = t.path().join("vol");
    make(&r, &["a/one.txt", "a/two.txt", "b/three.txt", "c/d/four.txt"]);
    let idx = scan::scan_new(&r, "ROOT");
    let file = t.path().join("i.bin");
    store::save(&idx, &file).unwrap();
    let loaded = store::load(&file).unwrap();
    assert_eq!(loaded.len(), idx.len());
    assert_eq!(found(&loaded, "txt", Opts::default()).len(), 4);

    std::thread::sleep(Duration::from_millis(50));
    fs::write(r.join("b/new-file.txt"), "hi").unwrap();
    let mut target = scan::Target::Own(DriveIndex::new("ROOT"));
    let st = scan::scan(&r, &mut target, Some(&loaded), &Default::default(), &Default::default(), &Default::default());
    let scan::Target::Own(fresh) = target else { panic!() };
    assert_eq!(st.read, 1, "only the changed folder is read again");
    assert!(st.reused >= 3);
    assert_eq!(found(&fresh, "new-file", Opts::default()), ["new-file.txt"]);
    assert_eq!(fresh.len(), loaded.len() + 1);

    // a damaged file is refused
    let mut bytes = fs::read(&file).unwrap();
    bytes.truncate(bytes.len() - 10);
    fs::write(&file, bytes).unwrap();
    assert!(store::load(&file).is_err());
}

#[test]
fn drives_live_updates_unplug_and_restart() {
    let t = tempfile::tempdir().unwrap();
    let (r1, r2, data) = (t.path().join("d1"), t.path().join("d2"), t.path().join("data"));
    make(&r1, &["docs/alpha-report.txt", "x/y/beta.txt"]);
    make(&r2, &["usb/gamma-report.txt"]);
    let (d1, d2) = (drive(&r1, "d1", "NTFS"), drive(&r2, "d2", "exFAT"));

    let app = Seekr::new(data.clone());
    app.sync_drives(vec![d1.clone(), d2.clone()]);
    assert!(app.wait_idle(Duration::from_secs(30)));
    assert_eq!(search(&app, "w", "report"), 2);
    let rows = app.rows("w", 0, 10);
    assert_eq!(rows.iter().map(|r| r.drive.as_str()).collect::<Vec<_>>(), ["d1", "d2"]);

    // live updates: add, delete and rename (a folder with content)
    std::thread::sleep(Duration::from_millis(500));
    make(&r1, &["docs/delta-report.txt", "newdir/inside/epsilon-report.txt"]);
    fs::remove_file(r1.join("docs/alpha-report.txt")).unwrap();
    fs::rename(r1.join("x"), r1.join("z")).unwrap();
    assert!(wait_for(|| search(&app, "w", "report") == 3), "added and deleted files should show up");
    assert!(wait_for(|| { search(&app, "w", "beta"); app.rows("w", 0, 5).iter().any(|r| r.path.contains('z')) }), "renamed folder should show up");
    assert_eq!(search(&app, "w", "alpha"), 0);

    // unplug d2: its results go; plug it back: they return, with changes made meanwhile
    app.sync_drives(vec![d1.clone()]);
    assert_eq!(search(&app, "w", "gamma"), 0);
    assert_eq!(app.statuses().iter().find(|s| s.key == "d2").unwrap().state, "disconnected");
    fs::write(r2.join("usb/while-away-report.txt"), "x").unwrap();
    app.sync_drives(vec![d1.clone(), d2.clone()]);
    assert!(app.wait_idle(Duration::from_secs(30)));
    assert_eq!(search(&app, "w", "gamma"), 1);
    assert_eq!(search(&app, "w", "while-away"), 1);

    // switched off by the user
    app.set_drive_enabled("d2", false);
    app.sync_drives(vec![d1.clone(), d2.clone()]);
    assert_eq!(search(&app, "w", "gamma"), 0);
    assert_eq!(app.statuses().iter().find(|s| s.key == "d2").unwrap().state, "off");

    // restart: the saved index is used
    app.shutdown();
    let again = Seekr::new(data);
    again.sync_drives(vec![d1]);
    assert!(again.wait_idle(Duration::from_secs(30)));
    assert_eq!(search(&again, "w", "epsilon"), 1);
}

#[test]
fn each_window_keeps_its_own_results() {
    let t = tempfile::tempdir().unwrap();
    make(t.path(), &["v/apple.txt", "v/banana.txt"]);
    let app = Seekr::new(t.path().join("data"));
    app.sync_drives(vec![drive(&t.path().join("v"), "w", "NTFS")]);
    assert!(app.wait_idle(Duration::from_secs(30)));
    search(&app, "one", "apple");
    search(&app, "two", "banana");
    assert_eq!(app.rows("one", 0, 5)[0].name, "apple.txt");
    assert!(app.full_path("one", 0).unwrap().ends_with("apple.txt"));
    assert_eq!(app.rows("two", 0, 5)[0].name, "banana.txt");
    app.forget("two");
    assert!(app.rows("two", 0, 5).is_empty() && app.full_path("two", 0).is_none());
}

#[test]
fn results_stop_resolving_when_the_index_is_replaced() {
    let t = tempfile::tempdir().unwrap();
    make(t.path(), &["v/apple.txt"]);
    let app = Seekr::new(t.path().join("data"));
    let d = drive(&t.path().join("v"), "w", "NTFS");
    app.sync_drives(vec![d.clone()]);
    assert!(app.wait_idle(Duration::from_secs(30)));
    search(&app, "one", "apple");
    assert!(app.full_path("one", 0).is_some());
    // unplug and plug back in: the index is loaded again, which makes older result lists stale
    app.sync_drives(vec![]);
    app.sync_drives(vec![d]);
    assert!(app.wait_idle(Duration::from_secs(30)));
    assert!(app.full_path("one", 0).is_none(), "an old result list must not point at a different file");
}

#[test]
fn sorting() {
    let t = tempfile::tempdir().unwrap();
    make(t.path(), &["v/b/bb.txt", "v/a/aa.txt", "v/a/zz.txt"]);
    fs::write(t.path().join("v/a/zz.txt"), vec![0u8; 5000]).unwrap();
    let app = Seekr::new(t.path().join("data"));
    app.sync_drives(vec![drive(&t.path().join("v"), "s", "NTFS")]);
    assert!(app.wait_idle(Duration::from_secs(30)));
    app.search("w", "txt", Opts::default(), SortKey::Size, true).unwrap();
    assert_eq!(app.rows("w", 0, 1)[0].name, "zz.txt");
    app.search("w", "txt", Opts::default(), SortKey::Name, false).unwrap();
    assert_eq!(app.rows("w", 0, 1)[0].name, "aa.txt");
    app.search("w", "txt", Opts::default(), SortKey::Path, true).unwrap();
    assert_eq!(app.rows("w", 0, 1)[0].name, "bb.txt");
}

fn http_get(port: u16, host: &str, target: &str) -> String {
    let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    write!(s, "GET {target} HTTP/1.1\r\nHost: {host}\r\n\r\n").unwrap();
    let mut out = String::new();
    let _ = s.read_to_string(&mut out);
    out
}

#[test]
fn http_server_is_closed_to_other_host_names() {
    let t = tempfile::tempdir().unwrap();
    make(t.path(), &["v/needle.txt"]);
    let app = Seekr::new(t.path().join("data"));
    assert!(!app.settings.read().unwrap().http_enabled, "off by default");
    app.sync_drives(vec![drive(&t.path().join("v"), "h", "NTFS")]);
    assert!(app.wait_idle(Duration::from_secs(30)));
    server::start(app.clone(), 18765).unwrap();
    assert!(http_get(18765, "127.0.0.1:18765", "/?s=needle&json=1").contains("needle.txt"));
    assert!(http_get(18765, "localhost:18765", "/?s=needle&json=1").starts_with("HTTP/1.1 200"));
    assert!(http_get(18765, "evil.example", "/?s=needle&json=1").starts_with("HTTP/1.1 403"));
    assert!(http_get(18765, "127.0.0.1:18765", "/?s=%c3%a9%").starts_with("HTTP/1.1 200")); // odd input must not crash
}

#[cfg(windows)]
#[test]
fn detects_real_windows_drives() {
    let d = seekr_engine::drives::detect();
    assert!(d.iter().any(|x| x.id == "C:" && x.fs.eq_ignore_ascii_case("ntfs")), "C: should be found: {d:?}");
}

#[test]
fn media_and_documents_come_first_and_type_sorts() {
    let t = tempfile::tempdir().unwrap();
    make(t.path(), &["v/a/clip.mp4", "v/a/photo.JPEG", "v/a/sys.dll", "v/a/readme", "v/a/notes.pdf", "v/a/driver.sys"]);
    let app = Seekr::new(t.path().join("data"));
    app.sync_drives(vec![drive(&t.path().join("v"), "m", "NTFS")]);
    assert!(app.wait_idle(Duration::from_secs(30)));
    let names = |key, desc| {
        let n = app.search("w", "", Opts::default(), key, desc).unwrap();
        app.rows("w", 0, n).into_iter().map(|r| r.name).collect::<Vec<_>>()
    };
    // by name: media and documents first (a to z), then the rest (a to z), folders included
    assert_eq!(names(SortKey::Name, false), ["clip.mp4", "notes.pdf", "photo.JPEG", "a", "driver.sys", "readme", "sys.dll"]);
    // z to a: still media and documents first
    assert_eq!(names(SortKey::Name, true), ["photo.JPEG", "notes.pdf", "clip.mp4", "sys.dll", "readme", "driver.sys", "a"]);
    // by type: .jpeg .mp4 .pdf first, then no type (folder, readme), .dll, .sys
    assert_eq!(names(SortKey::Type, false), ["photo.JPEG", "clip.mp4", "notes.pdf", "a", "readme", "sys.dll", "driver.sys"]);
}

#[test]
fn filter_bar_and_changes_made_by_the_app() {
    use seekr_engine::manager::Filter;
    let t = tempfile::tempdir().unwrap();
    make(t.path(), &["v/a/clip.mp4", "v/a/photo.jpg", "v/a/sys.dll", "v/a/notes.pdf", "v/b/readme.txt"]);
    fs::write(t.path().join("v/a/big.pdf"), vec![0u8; 3 * 1024 * 1024]).unwrap();
    let app = Seekr::new(t.path().join("data"));
    app.sync_drives(vec![drive(&t.path().join("v"), "f", "NTFS")]);
    assert!(app.wait_idle(Duration::from_secs(30)));
    let find = |f: Filter| {
        let n = app.search_filtered("w", "", Opts::default(), SortKey::Name, false, &f).unwrap();
        let mut v: Vec<String> = app.rows("w", 0, n).into_iter().map(|r| r.name).collect();
        v.sort();
        v
    };
    let cat = |c: &str| Filter { cat: c.into(), ..Default::default() };
    assert_eq!(find(cat("media")), ["clip.mp4", "photo.jpg"]);
    assert_eq!(find(cat("docs")), ["big.pdf", "notes.pdf", "readme.txt"]);
    assert_eq!(find(cat("folders")), ["a", "b"]);
    assert_eq!(find(Filter { min_size: Some(1024 * 1024), ..Default::default() }), ["big.pdf"]);
    assert_eq!(find(Filter { max_size: Some(1024 * 1024 - 1), cat: "docs".into(), ..Default::default() }), ["notes.pdf", "readme.txt"]);
    assert_eq!(find(Filter { min_mtime: Some(i64::MAX), ..Default::default() }), Vec::<String>::new());
    assert_eq!(find(Filter { min_mtime: Some(0), cat: "media".into(), ..Default::default() }).len(), 2);

    // rename and delete done by the app show up in the index at once
    let from = t.path().join("v/a/notes.pdf");
    fs::rename(&from, t.path().join("v/a/minutes.pdf")).unwrap();
    app.refresh_after_change(&[from]);
    assert_eq!(find(cat("docs")), ["big.pdf", "minutes.pdf", "readme.txt"]);
    let gone = t.path().join("v/a/minutes.pdf");
    fs::remove_file(&gone).unwrap();
    app.refresh_after_change(&[gone]);
    assert_eq!(find(cat("docs")), ["big.pdf", "readme.txt"]);
    let st = app.statuses();
    assert!(st[0].rev >= 2, "the live-change counter should have moved: {}", st[0].rev);
}

#[test]
fn excluded_folders_are_left_out() {
    let t = tempfile::tempdir().unwrap();
    make(t.path(), &["keep/a.txt", "skip/b.txt", "skip/deep/c.txt", "skipper/d.txt"]);
    let skip = t.path().join("SKIP").to_string_lossy().replace('\\', "/");
    let mut target = scan::Target::Own(DriveIndex::new(&t.path().to_string_lossy()));
    scan::scan_excluding(t.path(), &mut target, None, &Default::default(), &Default::default(), &Default::default(), &[skip.clone()]);
    let scan::Target::Own(idx) = target else { unreachable!() };
    let o = Opts::default();
    assert_eq!(found(&idx, "ext:txt", o), ["a.txt", "d.txt"]);
    assert!(scan::is_excluded(&t.path().join("skip").join("deep"), &[skip.clone()]));
    assert!(!scan::is_excluded(&t.path().join("skipper"), &[skip]));
}
