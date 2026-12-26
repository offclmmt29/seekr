//! Optional HTTP search page. OFF by default; when started it listens on 127.0.0.1 only.
//! Plain `GET /?s=query[&json=1]`; read-only. (FTP is not implemented.)
use crate::manager::{Seekr, SortKey};
use crate::query::Opts;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;

pub fn start(app: Arc<Seekr>, port: u16) -> std::io::Result<()> {
    let l = TcpListener::bind(("127.0.0.1", port))?;
    std::thread::spawn(move || {
        for s in l.incoming().flatten() { let a = app.clone(); std::thread::spawn(move || { let _ = handle(a, s); }); }
    });
    Ok(())
}

fn url_decode(s: &str) -> String {
    let b = s.as_bytes();
    let (mut o, mut i) = (Vec::new(), 0);
    while i < b.len() {
        match b[i] {
            b'+' => { o.push(b' '); i += 1; }
            b'%' if i + 2 < b.len() => {
                if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) { o.push(v); i += 3; } else { o.push(b'%'); i += 1; }
            }
            c => { o.push(c); i += 1; }
        }
    }
    String::from_utf8_lossy(&o).into_owned()
}

fn esc(s: &str) -> String { s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;") }

fn handle(app: Arc<Seekr>, mut s: TcpStream) -> std::io::Result<()> {
    s.set_read_timeout(Some(std::time::Duration::from_secs(5)))?;
    let mut buf = [0u8; 4096];
    let n = s.read(&mut buf)?;
    let req = String::from_utf8_lossy(&buf[..n]);
    let target = req.lines().next().unwrap_or("").split(' ').nth(1).unwrap_or("/");
    let (mut q, mut json) = (String::new(), false);
    for kv in target.split_once('?').map_or("", |x| x.1).split('&') {
        match kv.split_once('=') { Some(("s", v)) => q = url_decode(v), Some(("json", "1")) => json = true, _ => {} }
    }
    let (body, ctype) = match app.search(&q, Opts::default(), SortKey::Name, false) {
        Ok(_) => {
            let rows = app.rows(0, 200);
            if json { (serde_json::to_string(&rows).unwrap_or_default(), "application/json") }
            else {
                let mut h = format!("<!doctype html><meta charset=utf-8><title>Seekr</title><form><input name=s value=\"{}\" autofocus><button>Search</button></form><table>", esc(&q));
                for r in rows { h += &format!("<tr><td>{}</td><td>{}</td></tr>", esc(&r.name), esc(&r.path)); }
                (h + "</table>", "text/html; charset=utf-8")
            }
        }
        Err(e) => (format!("error: {}", esc(&e)), "text/plain"),
    };
    write!(s, "HTTP/1.1 200 OK\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
}
