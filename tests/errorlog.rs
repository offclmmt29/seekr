use seekr_engine::errorlog::{details, record, redact};

#[test]
fn removes_personal_details() {
    let t = redact(r"failed at C:\Users\Maria Lopez\AppData\x and /home/maria/y, mail maria@example.com on DESKTOP-9XK", &["DESKTOP-9XK".into()]);
    assert!(!t.contains("Maria Lopez") && !t.contains("maria@") && !t.contains("DESKTOP-9XK") && !t.contains("/home/maria"), "{t}");
    assert!(t.contains(r"C:\Users\<user>") && t.contains("<email>") && t.contains("<name>"));
}

#[test]
fn keeps_only_recent_lines_and_hides_names_in_details() {
    let d = tempfile::tempdir().unwrap();
    for i in 0..300 { record(d.path(), &format!("update: problem {i} for C:\\Users\\Sam\\x")); }
    let n = std::fs::read_to_string(d.path().join("errors.log")).unwrap().lines().count();
    assert_eq!(n, 200);
    let t = details(d.path(), "1.2.3", &[]);
    assert!(t.contains("Seekr 1.2.3") && t.contains("problem 299") && !t.contains("problem 100") && !t.contains("Sam"));
}

#[test]
fn says_so_when_there_are_no_errors() {
    let d = tempfile::tempdir().unwrap();
    assert!(details(d.path(), "1.0.0", &[]).contains("No errors have been recorded."));
}
