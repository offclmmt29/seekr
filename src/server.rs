//! The optional HTTP search page. It is OFF by default. When it is switched on it listens on
//! 127.0.0.1 only, is read-only, and only answers requests addressed to 127.0.0.1 or localhost
//! (so a web page cannot reach it through a made-up host name).
//!   GET /?s=<search>          a small web page with the first 200 results
//!   GET /?s=<search>&json=1   the same as JSON
use crate::manager::{Seekr, SortKey};
use crate::query::Opts;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

const OWNER: &str = "http";
const MAX_CONNECTIONS: usize = 8;

pub fn start(app: Arc<Seekr>, port: u16) -> std::io::Result<()> {
    let listener = TcpListener::bind(("127.0.0.1", port))?;
    let active = Arc::new(AtomicUsize::new(0));
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            if active.fetch_add(1, Ordering::SeqCst) >= MAX_CONNECTIONS {
                active.fetch_sub(1, Ordering::SeqCst);
                continue; // too busy: drop the connection
            }
            let (app, active) = (app.clone(), active.clone());
            std::thread::spawn(move || {
                let _ = serve(&app, stream);
                active.fetch_sub(1, Ordering::SeqCst);
            });
        }
    });
    Ok(())
}

fn hex(b: u8) -> Option<u8> { (b as char).to_digit(16).map(|d| d as u8) }

fn url_decode(s: &str) -> String {
    let b = s.as_bytes();
    let (mut out, mut i) = (Vec::new(), 0);
    while i < b.len() {
        match b[i] {
            b'+' => { out.push(b' '); i += 1; }
            b'%' => match (b.get(i + 1).and_then(|&c| hex(c)), b.get(i + 2).and_then(|&c| hex(c))) {
                (Some(h), Some(l)) => { out.push(h * 16 + l); i += 3; }
                _ => { out.push(b'%'); i += 1; }
            },
            c => { out.push(c); i += 1; }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn host_ok(request: &str) -> bool {
    request.lines().skip(1).any(|l| {
        let Some((name, value)) = l.split_once(':') else { return false };
        if !name.eq_ignore_ascii_case("host") { return false; }
        let host = value.trim().rsplit_once(':').map_or(value.trim(), |h| h.0);
        host == "127.0.0.1" || host.eq_ignore_ascii_case("localhost")
    })
}

fn reply(s: &mut TcpStream, status: &str, ctype: &str, body: &str) -> std::io::Result<()> {
    write!(s, "HTTP/1.1 {status}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
}

fn serve(app: &Seekr, mut s: TcpStream) -> std::io::Result<()> {
    s.set_read_timeout(Some(Duration::from_secs(5)))?;
    let mut buf = [0u8; 4096];
    let n = s.read(&mut buf)?;
    let request = String::from_utf8_lossy(&buf[..n]);
    if !host_ok(&request) { return reply(&mut s, "403 Forbidden", "text/plain", "forbidden"); }
    let target = request.lines().next().unwrap_or("").split(' ').nth(1).unwrap_or("/");
    let (mut q, mut json) = (String::new(), false);
    for kv in target.split_once('?').map_or("", |x| x.1).split('&') {
        match kv.split_once('=') {
            Some(("s", v)) => q = url_decode(v),
            Some(("json", "1")) => json = true,
            _ => {}
        }
    }
    match app.search(OWNER, &q, Opts::default(), SortKey::Name, false) {
        Ok(_) => {
            let rows = app.rows(OWNER, 0, 200);
            if json {
                reply(&mut s, "200 OK", "application/json", &serde_json::to_string(&rows).unwrap_or_default())
            } else {
                let mut h = format!("<!doctype html><meta charset=utf-8><title>Seekr</title><form><input name=s value=\"{}\" autofocus> <button>Search</button></form><table>", escape(&q));
                for r in rows { h += &format!("<tr><td>{}</td><td>{}</td></tr>", escape(&r.name), escape(&r.path)); }
                reply(&mut s, "200 OK", "text/html; charset=utf-8", &(h + "</table>"))
            }
        }
        Err(e) => reply(&mut s, "400 Bad Request", "text/plain", &e),
    }
}
