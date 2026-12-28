//! The updater, tested against a small local server that plays the part of the releases repository.
use seekr_engine::update::{backup_settings, is_newer, Updater};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::net::TcpListener;

fn serve(exe: Vec<u8>, sha: Option<String>, tag: &'static str) -> String {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    let b2 = base.clone();
    std::thread::spawn(move || {
        for s in l.incoming() {
            let Ok(mut s) = s else { continue };
            let (exe, sha, base) = (exe.clone(), sha.clone(), b2.clone());
            std::thread::spawn(move || {
                let mut buf = [0u8; 2048];
                let n = s.read(&mut buf).unwrap_or(0);
                let line = String::from_utf8_lossy(&buf[..n]).lines().next().unwrap_or("").to_string();
                let (ctype, body): (&str, Vec<u8>) = if line.contains("/latest") {
                    let sha_asset = if sha.is_some() { format!(r#",{{"name":"Seekr-Setup.exe.sha256","size":64,"browser_download_url":"{base}/Seekr-Setup.exe.sha256"}}"#) } else { String::new() };
                    let j = format!(
                        r#"{{"tag_name":"{tag}","assets":[{{"name":"Seekr-Setup.exe","size":{},"browser_download_url":"{base}/Seekr-Setup.exe"}}{sha_asset}]}}"#,
                        exe.len()
                    );
                    ("application/json", j.into_bytes())
                } else if line.contains("Seekr-Setup.exe.sha256") {
                    ("text/plain", format!("{}  Seekr-Setup.exe\n", sha.clone().unwrap_or_default()).into_bytes())
                } else if line.contains("Seekr-Setup.exe") {
                    ("application/octet-stream", exe)
                } else {
                    let _ = s.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                    return;
                };
                let _ = s.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).as_bytes());
                let _ = s.write_all(&body);
            });
        }
    });
    format!("{base}/latest")
}

fn fake_setup() -> Vec<u8> {
    let mut v = b"MZ".to_vec();
    v.extend((0..300_000u32).map(|i| (i % 251) as u8));
    v
}
fn sha(b: &[u8]) -> String { Sha256::digest(b).iter().map(|x| format!("{x:02x}")).collect() }
fn updater(dir: &std::path::Path, api: String) -> std::sync::Arc<Updater> { Updater::new(dir.join("update"), api) }

#[test]
fn versions_compare_by_number() {
    assert!(is_newer("1.0.10", "1.0.9"));
    assert!(is_newer("v2.0", "1.9.9"));
    assert!(!is_newer("1.0.0", "1.0.0"));
    assert!(!is_newer("1.0", "1.0.0"));
    assert!(!is_newer("nonsense", "1.0.0"));
}

#[test]
fn finds_downloads_and_verifies_a_good_installer() {
    let exe = fake_setup();
    let api = serve(exe.clone(), Some(sha(&exe)), "v999.0.0");
    let dir = tempfile::tempdir().unwrap();
    let u = updater(dir.path(), api);
    assert_eq!(u.info().state, "idle");
    u.check_now();
    let i = u.info();
    assert_eq!((i.state.as_str(), i.latest.as_str(), i.size), ("avail", "999.0.0", exe.len() as u64), "{i:?}");
    let file = u.download_now().unwrap();
    assert_eq!(std::fs::read(&file).unwrap(), exe, "the checked installer is ready to run");
    assert_eq!(u.info().done, exe.len() as u64);
}

#[test]
fn says_up_to_date_when_nothing_is_newer() {
    let exe = fake_setup();
    let api = serve(exe.clone(), Some(sha(&exe)), "v0.0.1");
    let u = updater(tempfile::tempdir().unwrap().path(), api);
    u.check_now();
    assert_eq!(u.info().state, "ok");
}

#[test]
fn refuses_a_damaged_download() {
    let exe = fake_setup();
    let api = serve(exe.clone(), Some(sha(b"something else")), "v999.0.0");
    let dir = tempfile::tempdir().unwrap();
    let u = updater(dir.path(), api);
    u.check_now();
    let e = u.download_now().unwrap_err();
    assert!(e.contains("checksum does not match") && e.contains("Nothing was installed"), "{e}");
    assert_eq!(u.info().state, "fail");
    assert!(!dir.path().join("update").join("Seekr-Setup.exe").exists(), "nothing may be left to install");
}

#[test]
fn refuses_one_changed_byte() {
    let exe = fake_setup();
    let good = sha(&exe);
    let mut changed = exe.clone();
    changed[1000] ^= 1;
    let api = serve(changed, Some(good), "v999.0.0");
    let dir = tempfile::tempdir().unwrap();
    let u = updater(dir.path(), api);
    u.check_now();
    assert!(u.download_now().unwrap_err().contains("checksum does not match"));
    assert!(!dir.path().join("update").join("Seekr-Setup.exe").exists());
}

#[test]
fn refuses_a_file_that_is_not_a_windows_program() {
    let junk = vec![b'x'; 5000];
    let api = serve(junk.clone(), Some(sha(&junk)), "v999.0.0");
    let u = updater(tempfile::tempdir().unwrap().path(), api);
    u.check_now();
    assert!(u.download_now().unwrap_err().contains("not a Windows program"));
}

#[test]
fn refuses_a_release_without_a_checksum_file() {
    let api = serve(fake_setup(), None, "v999.0.0");
    let u = updater(tempfile::tempdir().unwrap().path(), api);
    u.check_now();
    let i = u.info();
    assert_eq!(i.state, "fail");
    assert!(i.error.contains("no checksum"), "{}", i.error);
}

#[test]
fn refuses_downloads_from_anywhere_but_the_projects_github_releases() {
    // A release that points at a plain http address on another host must not be trusted.
    let exe = fake_setup();
    let api = serve(exe.clone(), Some(sha(&exe)), "v999.0.0");
    let u = Updater::new_strict(tempfile::tempdir().unwrap().path().join("u"), api);
    u.check_now();
    let i = u.info();
    assert_eq!(i.state, "fail");
    assert!(i.error.contains("doesn't trust"), "{}", i.error);
    assert!(seekr_engine::update::default_api().starts_with("https://api.github.com/repos/offclmmt29/seekr-releases/"), "the real update source is this project's public releases repository, over HTTPS");
}

#[test]
fn reports_an_unreachable_server_plainly() {
    let u = updater(tempfile::tempdir().unwrap().path(), "http://127.0.0.1:1/latest".into());
    u.check_now();
    let i = u.info();
    assert_eq!(i.state, "fail");
    assert!(i.error.contains("Can't reach the update server"), "{}", i.error);
}

#[test]
fn backs_up_settings_before_installing_and_keeps_three() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("settings.json"), r#"{"bookmarks":["report"]}"#).unwrap();
    std::fs::write(dir.path().join("index.bin"), vec![0u8; 1000]).unwrap();
    let first = backup_settings(dir.path()).unwrap();
    assert_eq!(std::fs::read_to_string(first.join("settings.json")).unwrap(), r#"{"bookmarks":["report"]}"#);
    assert!(!first.join("index.bin").exists(), "the index is rebuilt, not backed up");
    for _ in 0..5 {
        std::thread::sleep(std::time::Duration::from_millis(1100));
        backup_settings(dir.path()).unwrap();
    }
    let n = std::fs::read_dir(dir.path().join("backup")).unwrap().count();
    assert_eq!(n, 3);
    assert_eq!(std::fs::read_to_string(dir.path().join("settings.json")).unwrap(), r#"{"bookmarks":["report"]}"#, "the live settings are untouched");
}
