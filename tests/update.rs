//! The updater, tested against a small local server that plays the part of the releases repository.
use seekr_engine::sign;
use seekr_engine::update::{backup_settings, is_newer, Updater};
use std::io::{Read, Write};
use std::net::TcpListener;

fn serve(exe: Vec<u8>, sig: Option<String>, tag: &'static str) -> String {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    let b2 = base.clone();
    std::thread::spawn(move || {
        for s in l.incoming() {
            let Ok(mut s) = s else { continue };
            let (exe, sig, base) = (exe.clone(), sig.clone(), b2.clone());
            std::thread::spawn(move || {
                let mut buf = [0u8; 2048];
                let n = s.read(&mut buf).unwrap_or(0);
                let line = String::from_utf8_lossy(&buf[..n]).lines().next().unwrap_or("").to_string();
                let (ctype, body): (&str, Vec<u8>) = if line.contains("/latest") {
                    let sig_asset = if sig.is_some() { format!(r#",{{"name":"Seekr-Setup.exe.sig","size":128,"browser_download_url":"{base}/Seekr-Setup.exe.sig"}}"#) } else { String::new() };
                    let j = format!(
                        r#"{{"tag_name":"{tag}","assets":[{{"name":"Seekr-Setup.exe","size":{},"browser_download_url":"{base}/Seekr-Setup.exe"}}{sig_asset}]}}"#,
                        exe.len()
                    );
                    ("application/json", j.into_bytes())
                } else if line.contains("Seekr-Setup.exe.sig") {
                    ("text/plain", format!("{}\n", sig.clone().unwrap_or_default()).into_bytes())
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

// A throwaway key, only for these tests. It is NOT the release key.
const TEST_KEY: &str = "0101010101010101010101010101010101010101010101010101010101010101";
const OTHER_KEY: &str = "0202020202020202020202020202020202020202020202020202020202020202";

fn fake_setup() -> Vec<u8> {
    let mut v = b"MZ".to_vec();
    v.extend((0..300_000u32).map(|i| (i % 251) as u8));
    v
}
fn updater(dir: &std::path::Path, api: String) -> std::sync::Arc<Updater> {
    Updater::with_key(dir.join("update"), api, sign::public_key_of(TEST_KEY).unwrap())
}

#[test]
fn versions_compare_by_number() {
    assert!(is_newer("1.0.10", "1.0.9"));
    assert!(is_newer("v2.0", "1.9.9"));
    assert!(!is_newer("1.0.0", "1.0.0"));
    assert!(!is_newer("1.0", "1.0.0"));
    assert!(!is_newer("nonsense", "1.0.0"));
}

#[test]
fn finds_downloads_and_verifies_a_signed_installer() {
    let exe = fake_setup();
    let api = serve(exe.clone(), Some(sign::sign(TEST_KEY, &exe).unwrap()), "v999.0.0");
    let dir = tempfile::tempdir().unwrap();
    let u = updater(dir.path(), api);
    assert_eq!(u.info().state, "idle");
    u.check_now();
    let i = u.info();
    assert_eq!((i.state.as_str(), i.latest.as_str(), i.size), ("avail", "999.0.0", exe.len() as u64), "{i:?}");
    let file = u.download_now().unwrap();
    assert_eq!(std::fs::read(&file).unwrap(), exe);
    assert_eq!(u.info().done, exe.len() as u64);
}

#[test]
fn says_up_to_date_when_nothing_is_newer() {
    let exe = fake_setup();
    let api = serve(exe.clone(), Some(sign::sign(TEST_KEY, &exe).unwrap()), "v0.0.1");
    let u = updater(tempfile::tempdir().unwrap().path(), api);
    u.check_now();
    assert_eq!(u.info().state, "ok");
}

#[test]
fn refuses_an_installer_signed_with_another_key() {
    let exe = fake_setup();
    let api = serve(exe.clone(), Some(sign::sign(OTHER_KEY, &exe).unwrap()), "v999.0.0");
    let dir = tempfile::tempdir().unwrap();
    let u = updater(dir.path(), api);
    u.check_now();
    let e = u.download_now().unwrap_err();
    assert!(e.contains("not signed by Seekr"), "{e}");
    assert_eq!(u.info().state, "fail");
    assert!(!dir.path().join("update").join("Seekr-Setup.exe").exists(), "nothing may be left to install");
}

#[test]
fn refuses_an_installer_that_was_changed_after_signing() {
    let exe = fake_setup();
    let sig = sign::sign(TEST_KEY, &exe).unwrap();
    let mut changed = exe.clone();
    changed[1000] ^= 1;
    let api = serve(changed, Some(sig), "v999.0.0");
    let dir = tempfile::tempdir().unwrap();
    let u = updater(dir.path(), api);
    u.check_now();
    assert!(u.download_now().unwrap_err().contains("not signed by Seekr"));
    assert!(!dir.path().join("update").join("Seekr-Setup.exe").exists());
}

#[test]
fn refuses_a_release_without_a_signature_file() {
    let exe = fake_setup();
    let api = serve(exe, None, "v999.0.0");
    let u = updater(tempfile::tempdir().unwrap().path(), api);
    u.check_now();
    let i = u.info();
    assert_eq!(i.state, "fail");
    assert!(i.error.contains("no signature"), "{}", i.error);
}

#[test]
fn the_real_updater_only_trusts_the_built_in_key() {
    // Updater::new uses the key built into the app, so a test-key signature must be refused.
    let exe = fake_setup();
    let api = serve(exe.clone(), Some(sign::sign(TEST_KEY, &exe).unwrap()), "v999.0.0");
    let dir = tempfile::tempdir().unwrap();
    let u = Updater::new(dir.path().join("update"), api);
    u.check_now();
    assert!(u.download_now().unwrap_err().contains("not signed by Seekr"));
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
