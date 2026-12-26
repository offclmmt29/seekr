//! The updater, tested against a small local server that plays the part of the releases repository.
use seekr_engine::update::{install_files, is_newer, Updater};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::net::TcpListener;

fn serve(exe: Vec<u8>, sha: String, tag: &'static str) -> String {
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
                    let j = format!(
                        r#"{{"tag_name":"{tag}","assets":[{{"name":"seekr.exe","size":{},"browser_download_url":"{base}/seekr.exe"}},{{"name":"seekr.exe.sha256","size":64,"browser_download_url":"{base}/seekr.exe.sha256"}}]}}"#,
                        exe.len()
                    );
                    ("application/json", j.into_bytes())
                } else if line.contains("seekr.exe.sha256") {
                    ("text/plain", format!("{sha}  seekr.exe\n").into_bytes())
                } else if line.contains("seekr.exe") {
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

fn fake_exe() -> Vec<u8> {
    let mut v = b"MZ".to_vec();
    v.extend((0..300_000u32).map(|i| (i % 251) as u8));
    v
}
fn sha(b: &[u8]) -> String { Sha256::digest(b).iter().map(|x| format!("{x:02x}")).collect() }

#[test]
fn versions_compare_by_number() {
    assert!(is_newer("1.0.10", "1.0.9"));
    assert!(is_newer("v2.0", "1.9.9"));
    assert!(!is_newer("1.0.0", "1.0.0"));
    assert!(!is_newer("1.0", "1.0.0"));
    assert!(!is_newer("nonsense", "1.0.0"));
}

#[test]
fn finds_downloads_and_checks_a_newer_version() {
    let exe = fake_exe();
    let api = serve(exe.clone(), sha(&exe), "v999.0.0");
    let dir = tempfile::tempdir().unwrap();
    let u = Updater::new(dir.path().join("update"), api);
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
    let exe = fake_exe();
    let api = serve(exe.clone(), sha(&exe), "v0.0.1");
    let u = Updater::new(tempfile::tempdir().unwrap().path().join("u"), api);
    u.check_now();
    assert_eq!(u.info().state, "ok");
}

#[test]
fn refuses_a_damaged_download() {
    let exe = fake_exe();
    let api = serve(exe.clone(), sha(b"something else"), "v999.0.0");
    let dir = tempfile::tempdir().unwrap();
    let u = Updater::new(dir.path().join("update"), api);
    u.check_now();
    let e = u.download_now().unwrap_err();
    assert!(e.contains("checksum"), "{e}");
    assert_eq!(u.info().state, "fail");
    assert!(!dir.path().join("update").join("seekr-new.exe").exists());
}

#[test]
fn reports_an_unreachable_server_plainly() {
    let u = Updater::new(tempfile::tempdir().unwrap().path().join("u"), "http://127.0.0.1:1/latest".into());
    u.check_now();
    let i = u.info();
    assert_eq!(i.state, "fail");
    assert!(i.error.contains("Can't reach the update server"), "{}", i.error);
}

#[test]
fn swaps_in_the_new_exe_and_keeps_the_old_one_aside() {
    let dir = tempfile::tempdir().unwrap();
    let cur = dir.path().join("seekr.exe");
    let new = dir.path().join("seekr-new.exe");
    std::fs::write(&cur, b"MZold").unwrap();
    std::fs::write(&new, b"MZnew").unwrap();
    install_files(&cur, &new).unwrap();
    assert_eq!(std::fs::read(&cur).unwrap(), b"MZnew");
    assert_eq!(std::fs::read(dir.path().join("seekr.exe.old")).unwrap(), b"MZold");
    // a missing new file must leave the current one in place
    let e = install_files(&cur, &dir.path().join("missing.exe")).unwrap_err();
    assert!(e.contains("current version was kept"), "{e}");
    assert_eq!(std::fs::read(&cur).unwrap(), b"MZnew");
}

/// The case that matters on Windows: the exe being replaced is running right now.
#[cfg(windows)]
#[test]
fn can_replace_an_exe_while_it_is_running() {
    let dir = tempfile::tempdir().unwrap();
    let cur = dir.path().join("seekr.exe");
    std::fs::copy(r"C:\Windows\System32\ping.exe", &cur).unwrap();
    let mut child = std::process::Command::new(&cur).args(["-n", "30", "127.0.0.1"]).stdout(std::process::Stdio::null()).spawn().expect("start the copy");
    std::thread::sleep(std::time::Duration::from_millis(800));
    assert!(child.try_wait().unwrap().is_none(), "the copy should still be running");
    let new = dir.path().join("seekr-new.exe");
    std::fs::write(&new, b"MZnew").unwrap();
    install_files(&cur, &new).unwrap();
    assert_eq!(std::fs::read(&cur).unwrap(), b"MZnew");
    let _ = child.kill();
    let _ = child.wait();
}
