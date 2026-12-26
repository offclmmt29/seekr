//! Search text -> a query that can be run over an index.
//!
//! Words are AND-ed. `a|b` means a OR b. `!word` excludes. "quoted phrase" keeps spaces.
//! `*` and `?` are wildcards. `path:word` matches the full path. `ext:pdf;docx`,
//! `size:>10mb`, `dm:>2026-01-31` (modified date), `folder:` and `file:`.
//! The three toggles are match case, match path and regular expression.
use crate::index::*;
use memchr::memmem;
use rayon::prelude::*;
use regex::bytes::{Regex, RegexBuilder};

#[derive(Clone, Copy, Default, Debug)]
pub struct Opts {
    pub case: bool,
    pub path: bool,
    pub regex: bool,
}

#[derive(Clone, Copy, Debug)]
enum Cmp { Lt, Le, Eq, Ge, Gt }

enum Piece {
    Text(Vec<u8>),
    Pattern(Regex),
}

struct Term {
    pieces: Vec<Piece>, // any of these
    not: bool,
    on_path: bool,
    /// For a wildcard term: a literal part that must be present, used to skip most entries fast.
    literal: Option<Vec<u8>>,
}

struct Day { cmp: Cmp, start: i64, end: i64 }

pub struct Query {
    terms: Vec<Term>,
    sizes: Vec<(Cmp, i64)>,
    days: Vec<Day>,
    exts: Vec<Vec<u8>>,
    only_dirs: Option<bool>,
    case: bool,
    /// (term index, finder, whether a hit already proves the term)
    quick: Option<(usize, memmem::Finder<'static>, bool)>,
}

fn words(s: &str) -> Vec<String> {
    let (mut out, mut cur, mut quoted) = (Vec::new(), String::new(), false);
    for ch in s.chars() {
        match ch {
            '"' => quoted = !quoted,
            c if c.is_whitespace() && !quoted => {
                if !cur.is_empty() { out.push(std::mem::take(&mut cur)); }
            }
            c => cur.push(c),
        }
    }
    if !cur.is_empty() { out.push(cur); }
    out
}

fn cmp_and_rest(s: &str) -> (Cmp, &str) {
    for (p, c) in [(">=", Cmp::Ge), ("<=", Cmp::Le), (">", Cmp::Gt), ("<", Cmp::Lt), ("=", Cmp::Eq)] {
        if let Some(r) = s.strip_prefix(p) { return (c, r); }
    }
    (Cmp::Eq, s)
}

/// "10", "10kb", "1.5 mb" ... in bytes.
pub fn parse_size(s: &str) -> Option<i64> {
    let s = s.trim().to_ascii_lowercase();
    let n = s.find(|c: char| !(c.is_ascii_digit() || c == '.')).unwrap_or(s.len());
    let v: f64 = s[..n].parse().ok()?;
    let unit = match s[n..].trim() {
        "" | "b" => 1.0,
        "k" | "kb" => 1024.0,
        "m" | "mb" => 1_048_576.0,
        "g" | "gb" => 1_073_741_824.0,
        "t" | "tb" => 1_099_511_627_776.0,
        _ => return None,
    };
    Some((v * unit) as i64)
}

fn days_since_1970(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
}

/// "2026-12-31" -> (start, end) of that day in ms.
pub fn parse_day(s: &str) -> Option<(i64, i64)> {
    let p: Vec<&str> = s.split('-').collect();
    if p.len() != 3 { return None; }
    let (y, m, d): (i64, i64, i64) = (p[0].parse().ok()?, p[1].parse().ok()?, p[2].parse().ok()?);
    if !(1..=9999).contains(&y) || !(1..=12).contains(&m) || !(1..=31).contains(&d) { return None; }
    let start = days_since_1970(y, m, d) * 86_400_000;
    Some((start, start + 86_400_000))
}

fn regex_of(p: &str, case: bool) -> Result<Regex, String> {
    RegexBuilder::new(p).case_insensitive(!case).size_limit(8 << 20).build().map_err(|e| e.to_string())
}

fn wildcard_to_regex(w: &str) -> String {
    let mut o = String::new();
    for c in w.chars() {
        match c {
            '*' => o.push_str(".*"),
            '?' => o.push('.'),
            c => o.push_str(&regex::escape(&c.to_string())),
        }
    }
    o
}

impl Query {
    pub fn parse(text: &str, o: Opts) -> Result<Query, String> {
        let mut q = Query { terms: vec![], sizes: vec![], days: vec![], exts: vec![], only_dirs: None, case: o.case, quick: None };
        if o.regex {
            if !text.trim().is_empty() {
                q.terms.push(Term { pieces: vec![Piece::Pattern(regex_of(text.trim(), o.case)?)], not: false, on_path: o.path, literal: None });
            }
            return Ok(q);
        }
        for w in words(text) {
            let lower = w.to_ascii_lowercase();
            if let Some(v) = lower.strip_prefix("size:") {
                let (c, r) = cmp_and_rest(v);
                q.sizes.push((c, parse_size(r).ok_or_else(|| format!("Not a size: {v}"))?));
            } else if let Some(v) = lower.strip_prefix("dm:") {
                let (c, r) = cmp_and_rest(v);
                let (start, end) = parse_day(r).ok_or_else(|| format!("Not a date (use YYYY-MM-DD): {v}"))?;
                q.days.push(Day { cmp: c, start, end });
            } else if let Some(v) = lower.strip_prefix("ext:") {
                q.exts.extend(v.split(';').filter(|s| !s.is_empty()).map(|s| s.trim_start_matches('.').as_bytes().to_vec()));
            } else if lower == "folder:" {
                q.only_dirs = Some(true);
            } else if lower == "file:" {
                q.only_dirs = Some(false);
            } else {
                let (w, forced_path) = if w.len() >= 5 && w.is_char_boundary(5) && w[..5].eq_ignore_ascii_case("path:") { (w[5..].to_string(), true) } else { (w, false) };
                let (not, body) = match w.strip_prefix('!') { Some(r) => (true, r.to_string()), None => (false, w) };
                if body.is_empty() { continue; }
                let on_path = o.path || forced_path || body.contains('\\') || body.contains('/');
                let sep = std::path::MAIN_SEPARATOR.to_string();
                let (mut pieces, mut literal) = (Vec::new(), None);
                for a in body.split('|').filter(|a| !a.is_empty()) {
                    let a = a.replace(['/', '\\'], &sep);
                    if a.contains('*') || a.contains('?') {
                        let longest = a.split(['*', '?']).max_by_key(|p| p.len()).unwrap_or("");
                        if longest.len() >= 2 { literal = Some(if o.case { longest.as_bytes().to_vec() } else { fold(longest).into_bytes() }); }
                        pieces.push(Piece::Pattern(regex_of(&wildcard_to_regex(&a), o.case)?));
                    } else {
                        pieces.push(Piece::Text(if o.case { a.into_bytes() } else { fold(&a).into_bytes() }));
                    }
                }
                if pieces.is_empty() { continue; }
                if pieces.len() > 1 { literal = None; }
                q.terms.push(Term { pieces, not, on_path, literal });
            }
        }
        // One plain positive name term drives a raw scan of the whole name arena.
        for (i, t) in q.terms.iter().enumerate() {
            if t.not || t.on_path || t.pieces.len() != 1 { continue; }
            match (&t.pieces[0], &t.literal) {
                (Piece::Text(n), _) => { q.quick = Some((i, memmem::Finder::new(n).into_owned(), true)); break; }
                (Piece::Pattern(_), Some(l)) => { q.quick = Some((i, memmem::Finder::new(l).into_owned(), false)); break; }
                _ => {}
            }
        }
        Ok(q)
    }

    pub fn is_empty(&self) -> bool {
        self.terms.is_empty() && self.sizes.is_empty() && self.days.is_empty() && self.exts.is_empty() && self.only_dirs.is_none()
    }

    fn test(&self, idx: &DriveIndex, id: u32, proven: Option<usize>) -> bool {
        let e = &idx.entries[id as usize];
        if e.is_gone() || id == 0 { return false; }
        if let Some(d) = self.only_dirs { if e.is_dir() != d { return false; } }
        if !self.sizes.is_empty() {
            if e.is_dir() { return false; }
            let size = e.size as i64;
            let ok = self.sizes.iter().all(|&(c, v)| match c {
                Cmp::Lt => size < v, Cmp::Le => size <= v, Cmp::Eq => size == v, Cmp::Ge => size >= v, Cmp::Gt => size > v,
            });
            if !ok { return false; }
        }
        for d in &self.days {
            let m = e.mtime;
            let ok = match d.cmp {
                Cmp::Eq => m >= d.start && m < d.end,
                Cmp::Gt => m >= d.end,
                Cmp::Ge => m >= d.start,
                Cmp::Lt => m < d.start,
                Cmp::Le => m < d.end,
            };
            if !ok { return false; }
        }
        if !self.exts.is_empty() {
            if e.is_dir() { return false; }
            let n = idx.folded_bytes(id);
            let Some(dot) = n.iter().rposition(|&b| b == b'.') else { return false };
            if !self.exts.iter().any(|x| x.as_slice() == &n[dot + 1..]) { return false; }
        }
        let mut full: Option<Vec<u8>> = None;
        for (ti, t) in self.terms.iter().enumerate() {
            if Some(ti) == proven { continue; }
            let hay: &[u8] = if t.on_path {
                let p = full.get_or_insert_with(|| {
                    let s = idx.full_path(id);
                    if self.case { s.into_bytes() } else { fold(&s).into_bytes() }
                });
                &p[..]
            } else if self.case {
                idx.name_bytes(id)
            } else {
                idx.folded_bytes(id)
            };
            let hit = t.pieces.iter().any(|p| match p {
                Piece::Text(n) => memmem::find(hay, n).is_some(),
                Piece::Pattern(r) => r.is_match(if t.on_path { hay } else { idx.name_bytes(id) }),
            });
            if hit == t.not { return false; }
        }
        true
    }

    /// Ids of all matches in one drive's index, in index order.
    pub fn run(&self, idx: &DriveIndex) -> Vec<u32> {
        const CHUNK: usize = 1 << 16;
        let n = idx.entries.len();
        let parts: Vec<Vec<u32>> = (0..n.div_ceil(CHUNK))
            .into_par_iter()
            .map(|c| {
                let (lo, hi) = (c * CHUNK, ((c + 1) * CHUNK).min(n));
                let mut out = Vec::new();
                if let Some((ti, finder, proves)) = &self.quick {
                    let (arena, off): (&[u8], fn(&Entry) -> usize) = if self.case {
                        (&idx.names, |e| e.name_off as usize)
                    } else {
                        (&idx.folded, |e| e.fold_off as usize)
                    };
                    let es = &idx.entries[lo..hi];
                    let start = off(&es[0]);
                    let last = &es[es.len() - 1];
                    let end = (off(last) + last.name_len.max(last.fold_len) as usize + 1).min(arena.len());
                    let mut previous = usize::MAX;
                    for hit in finder.find_iter(&arena[start..end]) {
                        let hit = hit + start;
                        let k = es.partition_point(|e| off(e) <= hit) - 1;
                        if k == previous { continue; }
                        previous = k;
                        let id = (lo + k) as u32;
                        if self.test(idx, id, if *proves { Some(*ti) } else { None }) { out.push(id); }
                    }
                } else {
                    for id in lo..hi {
                        if self.test(idx, id as u32, None) { out.push(id as u32); }
                    }
                }
                out
            })
            .collect();
        parts.concat()
    }
}
