//! Query parsing and parallel matching.
//! Syntax: words are AND-ed; `a|b` is OR; `!word` is NOT; "quoted phrase"; `*` and `?` wildcards;
//! `path:word`; `ext:pdf;docx`; `size:>10mb`; `dm:>2026-01-31`; `folder:` / `file:`.
//! Toggles: match case, match path, regex (the whole text is one regular expression).
use crate::index::*;
use memchr::memmem;
use rayon::prelude::*;
use regex::bytes::{Regex, RegexBuilder};

#[derive(Clone, Copy, Default, Debug)]
pub struct Opts { pub case: bool, pub path: bool, pub regex: bool }

#[derive(Clone, Copy, Debug)]
enum Cmp { Lt, Le, Eq, Ge, Gt }
impl Cmp {
    fn test(self, a: i64, b: i64) -> bool {
        match self { Cmp::Lt => a < b, Cmp::Le => a <= b, Cmp::Eq => a == b, Cmp::Ge => a >= b, Cmp::Gt => a > b }
    }
}

enum M { Sub(Vec<u8>), Re(Regex) }
struct Term { alts: Vec<M>, neg: bool, path: bool, lit: Option<Vec<u8>> }

pub struct Query {
    terms: Vec<Term>,
    size: Vec<(Cmp, i64)>,
    date: Vec<(Cmp, i64, i64)>, // cmp, day start ms, day end ms
    ext: Vec<Vec<u8>>,
    only_dirs: Option<bool>,
    case: bool,
    prefilter: Option<(usize, memmem::Finder<'static>, bool)>,
}

fn tokens(s: &str) -> Vec<String> {
    let (mut out, mut cur, mut q) = (Vec::new(), String::new(), false);
    for ch in s.chars() {
        match ch {
            '"' => q = !q,
            c if c.is_whitespace() && !q => { if !cur.is_empty() { out.push(std::mem::take(&mut cur)); } }
            c => cur.push(c),
        }
    }
    if !cur.is_empty() { out.push(cur); }
    out
}

fn split_cmp(s: &str) -> (Cmp, &str) {
    for (p, c) in [(">=", Cmp::Ge), ("<=", Cmp::Le), (">", Cmp::Gt), ("<", Cmp::Lt), ("=", Cmp::Eq)] {
        if let Some(r) = s.strip_prefix(p) { return (c, r); }
    }
    (Cmp::Eq, s)
}

pub fn parse_size(s: &str) -> Option<i64> {
    let s = s.trim().to_ascii_lowercase();
    let n = s.find(|c: char| !(c.is_ascii_digit() || c == '.')).unwrap_or(s.len());
    let v: f64 = s[..n].parse().ok()?;
    let mul = match s[n..].trim() { "" | "b" => 1.0, "k" | "kb" => 1024.0, "m" | "mb" => 1048576.0, "g" | "gb" => 1073741824.0, "t" | "tb" => 1099511627776.0, _ => return None };
    Some((v * mul) as i64)
}

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

pub fn parse_day(s: &str) -> Option<(i64, i64)> {
    let p: Vec<&str> = s.split('-').collect();
    if p.len() != 3 { return None; }
    let (y, m, d): (i64, i64, i64) = (p[0].parse().ok()?, p[1].parse().ok()?, p[2].parse().ok()?);
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) { return None; }
    let start = days_from_civil(y, m, d) * 86_400_000;
    Some((start, start + 86_400_000))
}

fn build_re(p: &str, case: bool) -> Result<Regex, String> {
    RegexBuilder::new(p).case_insensitive(!case).size_limit(8 << 20).build().map_err(|e| e.to_string())
}

fn glob_to_re(g: &str) -> String {
    let mut o = String::new();
    for c in g.chars() {
        match c { '*' => o.push_str(".*"), '?' => o.push('.'), c => o.push_str(&regex::escape(&c.to_string())) }
    }
    o
}

impl Query {
    pub fn parse(text: &str, o: Opts) -> Result<Query, String> {
        let mut q = Query { terms: vec![], size: vec![], date: vec![], ext: vec![], only_dirs: None, case: o.case, prefilter: None };
        if o.regex {
            if !text.trim().is_empty() {
                q.terms.push(Term { alts: vec![M::Re(build_re(text.trim(), o.case)?)], neg: false, path: o.path, lit: None });
            }
            return Ok(q);
        }
        for tok in tokens(text) {
            let low = tok.to_ascii_lowercase();
            if let Some(v) = low.strip_prefix("size:") {
                let (c, r) = split_cmp(v);
                q.size.push((c, parse_size(r).ok_or_else(|| format!("bad size: {v}"))?));
            } else if let Some(v) = low.strip_prefix("dm:") {
                let (c, r) = split_cmp(v);
                let (a, b) = parse_day(r).ok_or_else(|| format!("bad date (use YYYY-MM-DD): {v}"))?;
                q.date.push((c, a, b));
            } else if let Some(v) = low.strip_prefix("ext:") {
                q.ext.extend(v.split(';').filter(|s| !s.is_empty()).map(|s| s.trim_start_matches('.').as_bytes().to_vec()));
            } else if low == "folder:" { q.only_dirs = Some(true);
            } else if low == "file:" { q.only_dirs = Some(false);
            } else {
                let (tok, force_path) = match tok.get(..5).filter(|p| p.eq_ignore_ascii_case("path:")) { Some(_) => (tok[5..].to_string(), true), None => (tok, false) };
                let (neg, body) = match tok.strip_prefix('!') { Some(r) => (true, r.to_string()), None => (false, tok) };
                if body.is_empty() { continue; }
                let path = o.path || force_path || body.contains('\\') || body.contains('/');
                let mut alts = Vec::new();
                let mut lit = None;
                for a in body.split('|').filter(|a| !a.is_empty()) {
                    let a = a.replace(['/', '\\'], &std::path::MAIN_SEPARATOR.to_string());
                    if a.contains('*') || a.contains('?') {
                        let l = a.split(['*', '?']).max_by_key(|p| p.len()).unwrap_or("");
                        if l.len() >= 2 { lit = Some(if o.case { l.as_bytes().to_vec() } else { lower_name(l).into_bytes() }); }
                        alts.push(M::Re(build_re(&glob_to_re(&a), o.case)?)); }
                    else { alts.push(M::Sub(if o.case { a.into_bytes() } else { lower_name(&a).into_bytes() })); }
                }
                if !alts.is_empty() { let lit = if alts.len() == 1 { lit } else { None }; q.terms.push(Term { alts, neg, path, lit }); }
            }
        }
        // one plain, positive, name-only term drives a raw memory scan of the name arena
        for (i, t) in q.terms.iter().enumerate() {
            if !t.neg && !t.path && t.alts.len() == 1 {
                if let M::Sub(n) = &t.alts[0] { q.prefilter = Some((i, memmem::Finder::new(n).into_owned(), true)); break; }
                if let (M::Re(_), Some(l)) = (&t.alts[0], &t.lit) { q.prefilter = Some((i, memmem::Finder::new(l).into_owned(), false)); break; }
            }
        }
        Ok(q)
    }

    pub fn is_empty(&self) -> bool {
        self.terms.is_empty() && self.size.is_empty() && self.date.is_empty() && self.ext.is_empty() && self.only_dirs.is_none()
    }

    fn matches(&self, idx: &DriveIndex, i: u32, skip: Option<usize>) -> bool {
        let e = &idx.entries[i as usize];
        if e.is_deleted() || i == 0 { return false; }
        if let Some(d) = self.only_dirs { if e.is_dir() != d { return false; } }
        if !self.size.is_empty() && (e.is_dir() || !self.size.iter().all(|&(c, v)| c.test(e.size as i64, v))) { return false; }
        for &(c, a, b) in &self.date {
            let m = e.mtime;
            let ok = match c { Cmp::Eq => m >= a && m < b, Cmp::Gt => m >= b, Cmp::Ge => m >= a, Cmp::Lt => m < a, Cmp::Le => m < b };
            if !ok { return false; }
        }
        if !self.ext.is_empty() {
            if e.is_dir() { return false; }
            let n = idx.lower_bytes(i);
            let x = match n.iter().rposition(|&b| b == b'.') { Some(p) => &n[p + 1..], None => return false };
            if !self.ext.iter().any(|w| w.as_slice() == x) { return false; }
        }
        let mut path: Option<Vec<u8>> = None;
        for (ti, t) in self.terms.iter().enumerate() {
            if Some(ti) == skip { continue; }
            let hay: &[u8] = if t.path {
                let p = path.get_or_insert_with(|| {
                    let s = idx.full_path(i);
                    if self.case { s.into_bytes() } else { lower_name(&s).into_bytes() }
                });
                &p[..]
            } else if self.case { idx.name_bytes(i) } else { idx.lower_bytes(i) };
            let hit = t.alts.iter().any(|m| match m {
                M::Sub(n) => memmem::find(hay, n).is_some(),
                M::Re(r) => r.is_match(if t.path && !self.case { hay } else if t.path { hay } else { idx.name_bytes(i) }),
            });
            if hit == t.neg { return false; }
        }
        true
    }

    /// All matching entry ids of one drive, unsorted (index order).
    pub fn run(&self, idx: &DriveIndex) -> Vec<u32> {
        const CH: usize = 1 << 16;
        let n = idx.entries.len();
        let parts: Vec<Vec<u32>> = (0..n.div_ceil(CH)).into_par_iter().map(|c| {
            let (lo, hi) = (c * CH, ((c + 1) * CH).min(n));
            let mut out = Vec::new();
            if let Some((ti, f, skip)) = &self.prefilter {
                let (arena, off): (&[u8], fn(&Entry) -> usize) = if self.case { (&idx.names, |e| e.name_off as usize) } else { (&idx.lower, |e| e.lower_off as usize) };
                let ents = &idx.entries[lo..hi];
                let start = off(&ents[0]);
                let last = &ents[ents.len() - 1];
                let end = (off(last) + last.name_len.max(last.lower_len) as usize + 1).min(arena.len());
                let mut prev = usize::MAX;
                for h in f.find_iter(&arena[start..end]) {
                    let h = h + start;
                    let k = ents.partition_point(|e| off(e) <= h) - 1;
                    if k == prev { continue; }
                    prev = k;
                    let id = (lo + k) as u32;
                    if self.matches(idx, id, if *skip { Some(*ti) } else { None }) { out.push(id); }
                }
            } else {
                for id in lo..hi { if self.matches(idx, id as u32, None) { out.push(id as u32); } }
            }
            out
        }).collect();
        parts.concat()
    }
}
