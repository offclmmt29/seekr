use seekr_core::{drives::DriveInfo, index::*, manager::*, query::*, scan, store};
use std::fs;
use std::path::Path;
use std::time::Duration;

fn mk(root: &Path, files: &[&str]) {
    for f in files {
        let p = root.join(f);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, vec![b'x'; 100]).unwrap();
    }
}
fn names(idx: &DriveIndex, q: &str, o: Opts) -> Vec<String> {
    let mut v: Vec<String> = Query::parse(q, o).unwrap().run(idx).iter().map(|&i| idx.name(i).to_string()).collect();
    v.sort(); v
}
fn drive(root: &Path, key: &str, fsn: &str) -> DriveInfo {
    DriveInfo { key: key.into(), id: key.into(), root: root.to_path_buf(), fs: fsn.into(), removable: true, label: "T".into(), total_bytes: 0 }
}

#[test]
fn search_syntax() {
    let t = tempfile::tempdir().unwrap();
    mk(t.path(), &["a/Report-Final.PDF", "a/report-draft.docx", "b/invoice.pdf", "b/deep/Ünïcode-RAPPORT.txt", "b/notes.txt"]);
    let idx = scan::scan_new(t.path(), &t.path().to_string_lossy());
    let o = Opts::default();
    assert_eq!(names(&idx, "report", o), ["Report-Final.PDF", "report-draft.docx"]);
    assert_eq!(names(&idx, "report .pdf", o), ["Report-Final.PDF"]);
    assert_eq!(names(&idx, "report", Opts { case: true, ..o }), ["report-draft.docx"]);
    assert_eq!(names(&idx, "rep*pdf", o), ["Report-Final.PDF"]);
    assert_eq!(names(&idx, "ext:pdf", o), ["Report-Final.PDF", "invoice.pdf"]);
    assert_eq!(names(&idx, "report|invoice !draft", o), ["Report-Final.PDF", "invoice.pdf"]);
    assert_eq!(names(&idx, "ünïcode", o), ["Ünïcode-RAPPORT.txt"]);
    assert_eq!(names(&idx, "deep", o), ["deep"]);
    assert_eq!(names(&idx, "folder:", o).len(), 3);
    assert_eq!(names(&idx, "^notes\\.txt$", Opts { regex: true, ..o }), ["notes.txt"]);
    assert_eq!(names(&idx, "size:>50 ext:txt", o).len(), 2);
    assert!(names(&idx, "size:>1kb", o).is_empty());
    assert_eq!(names(&idx, "b/deep txt", o), ["Ünïcode-RAPPORT.txt"]);
    assert_eq!(names(&idx, "deep", Opts { path: true, ..o }).len(), 2); // folder + file under it
    assert_eq!(names(&idx, "dm:>2020-01-01 notes", o), ["notes.txt"]);
    assert!(names(&idx, "dm:<2020-01-01", o).is_empty());
    assert!(Query::parse("size:>zz", o).is_err());
    assert!(Query::parse("(", Opts { regex: true, ..o }).is_err());
}

#[test]
fn save_load_and_recheck() {
    let t = tempfile::tempdir().unwrap();
    let r = t.path().join("vol");
    mk(&r, &["a/one.txt", "a/two.txt", "b/three.txt", "c/d/four.txt"]);
    let idx = scan::scan_new(&r, "ROOT");
    let f = t.path().join("i.bin");
    store::save(&idx, &f).unwrap();
    let loaded = store::load(&f).unwrap();
    assert_eq!(loaded.len(), idx.len());
    assert_eq!(names(&loaded, "txt", Opts::default()).len(), 4);
    // damaged file is rejected, not trusted
    let mut b = fs::read(&f).unwrap(); b.truncate(b.len() - 10); fs::write(&f, b).unwrap();
    assert!(store::load(&f).is_err());
    // change one folder: re-check reads only it (plus anything with a changed timestamp)
    std::thread::sleep(Duration::from_millis(30));
    fs::write(r.join("b/new-file.txt"), "hi").unwrap();
    let mut sink = scan::Sink::Own(DriveIndex::new("ROOT"));
    let st = scan::scan(&r, &mut sink, Some(&loaded), &Default::default(), &Default::default());
    let scan::Sink::Own(fresh) = sink else { panic!() };
    assert_eq!(st.dirs_read, 1, "only the changed folder is re-read");
    assert!(st.dirs_reused >= 3);
    assert_eq!(names(&fresh, "new-file", Opts::default()), ["new-file.txt"]);
    assert_eq!(fresh.len(), loaded.len() + 1);
}

#[test]
fn manager_drives_live_updates_and_unplug() {
    let t = tempfile::tempdir().unwrap();
    let (r1, r2, data) = (t.path().join("d1"), t.path().join("d2"), t.path().join("data"));
    mk(&r1, &["docs/alpha-report.txt", "x/y/beta.txt"]);
    mk(&r2, &["usb/gamma-report.txt"]);
    let app = Seekr::new(data.clone());
    let (i1, i2) = (drive(&r1, "d1", "NTFS"), drive(&r2, "d2", "exFAT"));
    app.sync_drives(vec![i1.clone(), i2.clone()]);
    assert!(app.wait_idle(Duration::from_secs(10)));
    assert_eq!(app.search("report", Opts::default(), SortKey::Name, false).unwrap(), 2);
    let rows = app.rows(0, 10);
    assert_eq!(rows.iter().map(|r| r.drive.as_str()).collect::<Vec<_>>(), ["d1", "d2"]);
    assert!(rows[0].path.ends_with("docs"));

    // live update: add, delete, rename a folder with content
    std::thread::sleep(Duration::from_millis(300));
    mk(&r1, &["docs/delta-report.txt", "newdir/inside/epsilon-report.txt"]);
    fs::remove_file(r1.join("docs/alpha-report.txt")).unwrap();
    fs::rename(r1.join("x"), r1.join("z")).unwrap();
    let ok = (0..60).any(|_| { std::thread::sleep(Duration::from_millis(100)); app.search("report", Opts::default(), SortKey::Name, false).unwrap() == 3 && app.search("beta", Opts::default(), SortKey::Name, false).map(|_| app.rows(0, 5).iter().any(|r| r.path.contains("z"))).unwrap() });
    assert!(ok, "live updates were not applied");
    app.search("alpha", Opts::default(), SortKey::Name, false).unwrap();
    assert!(app.rows(0, 5).is_empty());

    // unplug d2: its results disappear; reconnect: they come back
    app.sync_drives(vec![i1.clone()]);
    assert_eq!(app.search("gamma", Opts::default(), SortKey::Name, false).unwrap(), 0);
    let st = app.statuses();
    assert_eq!(st.iter().find(|s| s.key == "d2").unwrap().state, "disconnected");
    fs::write(r2.join("usb/while-away-report.txt"), "x").unwrap();
    app.sync_drives(vec![i1.clone(), i2.clone()]);
    assert!(app.wait_idle(Duration::from_secs(10)));
    assert_eq!(app.search("report", Opts::default(), SortKey::Name, false).unwrap() >= 4, true);
    assert_eq!(app.search("while-away", Opts::default(), SortKey::Name, false).unwrap(), 1, "change made while unplugged is found after re-check");

    // user switches a drive off
    app.set_drive_enabled("d2", false);
    app.sync_drives(vec![i1.clone(), i2.clone()]);
    assert_eq!(app.search("gamma", Opts::default(), SortKey::Name, false).unwrap(), 0);
    assert_eq!(app.statuses().iter().find(|s| s.key == "d2").unwrap().state, "off");

    // restart: saved index gives results at once
    app.shutdown();
    let app2 = Seekr::new(data);
    app2.sync_drives(vec![i1]);
    assert!(app2.wait_idle(Duration::from_secs(10)));
    assert_eq!(app2.search("epsilon", Opts::default(), SortKey::Name, false).unwrap(), 1);
}

#[test]
fn sorting() {
    let t = tempfile::tempdir().unwrap();
    mk(t.path(), &["b/bb.txt", "a/aa.txt", "a/zz.txt"]);
    fs::write(t.path().join("a/zz.txt"), vec![0u8; 5000]).unwrap();
    let app = Seekr::new(t.path().join("data"));
    app.sync_drives(vec![drive(&t.path().join("a"), "s", "NTFS")]);
    assert!(app.wait_idle(Duration::from_secs(5)));
    app.search("txt", Opts::default(), SortKey::Size, true).unwrap();
    assert_eq!(app.rows(0, 1)[0].name, "zz.txt");
    app.search("txt", Opts::default(), SortKey::Name, true).unwrap();
    assert_eq!(app.rows(0, 1)[0].name, "zz.txt");
    app.search("txt", Opts::default(), SortKey::Path, false).unwrap();
    assert_eq!(app.rows(0, 2).len(), 2);
}
