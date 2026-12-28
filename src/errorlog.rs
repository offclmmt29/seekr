//! A small error log (`errors.log` in the app's data folder) and the "Copy error details" text.
//! Personal details (user name, computer name, email addresses, folder names under C:\Users) are removed
//! from the copied text, so it can be pasted into a chat.
use regex::Regex;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const FILE: &str = "errors.log";
const KEEP_LINES: usize = 200;
const MAX_LINE: usize = 600;

pub fn path(data: &Path) -> PathBuf { data.join(FILE) }

/// Adds one line to the log and keeps only the newest lines. Never panics; a logging problem is ignored.
pub fn record(data: &Path, msg: &str) {
    let secs = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let one: String = msg.replace(['\r', '\n'], " ").chars().take(MAX_LINE).collect();
    let _ = std::fs::create_dir_all(data);
    let p = path(data);
    let mut lines: Vec<String> = std::fs::read_to_string(&p).unwrap_or_default().lines().map(String::from).collect();
    lines.push(format!("[{secs}] {one}"));
    if lines.len() > KEEP_LINES { lines.drain(..lines.len() - KEEP_LINES); }
    if let Ok(mut f) = std::fs::File::create(&p) { let _ = f.write_all(lines.join("\n").as_bytes()); let _ = f.write_all(b"\n"); }
}

/// Removes personal details. `names` are extra words to hide (the Windows user name, the computer name).
pub fn redact(text: &str, names: &[String]) -> String {
    let mut s = text.to_string();
    for (re, to) in [
        (r"(?i)([a-z]:[\\/]+users[\\/]+)[^\\/\s]+", "${1}<user>"),
        (r"(?i)(/(?:home|users)/)[^/\s]+", "${1}<user>"),
        (r"[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}", "<email>"),
    ] {
        s = Regex::new(re).unwrap().replace_all(&s, to).into_owned();
    }
    for n in names.iter().filter(|n| n.trim().len() >= 2) {
        if let Ok(re) = Regex::new(&format!("(?i){}", regex::escape(n.trim()))) { s = re.replace_all(&s, "<name>").into_owned(); }
    }
    s
}

/// The text the Copy error details button puts on the clipboard.
pub fn details(data: &Path, version: &str, names: &[String]) -> String {
    let log = std::fs::read_to_string(path(data)).unwrap_or_default();
    let last: Vec<&str> = log.lines().rev().take(50).collect::<Vec<_>>().into_iter().rev().collect();
    let body = if last.is_empty() { "No errors have been recorded.".to_string() } else { last.join("\n") };
    redact(&format!("Seekr {version}\nWindows: {}\n\nRecent errors (time is Unix seconds):\n{body}\n", std::env::consts::OS), names)
}

/// Words to hide in copied text: the user name and the computer name.
pub fn private_names() -> Vec<String> {
    ["USERNAME", "USER", "COMPUTERNAME"].iter().filter_map(|k| std::env::var(k).ok()).collect()
}
