//! Command-line interface and benchmark harness.
//!   seekr-cli search <root> <query> [--case] [--path] [--regex]
//!   seekr-cli bench <root> <query>...
//!   seekr-cli synth <count> <query>...      (in-memory synthetic index, no disk)
use seekr_core::{index::*, query::*, scan, store};
use std::time::Instant;

fn show(idx: &DriveIndex, ids: &[u32], limit: usize) {
    for &i in ids.iter().take(limit) { println!("{}", idx.full_path(i)); }
    if ids.len() > limit { println!("... {} more", ids.len() - limit); }
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let flag = |f: &str| a.iter().any(|x| x == f);
    let pos: Vec<&String> = a.iter().filter(|x| !x.starts_with("--")).collect();
    let opts = Opts { case: flag("--case"), path: flag("--path"), regex: flag("--regex") };
    match pos.first().map(|s| s.as_str()) {
        Some("search") if pos.len() >= 3 => {
            let idx = scan::scan_new(std::path::Path::new(pos[1]), pos[1]);
            match Query::parse(pos[2], opts) { Ok(q) => show(&idx, &q.run(&idx), 50), Err(e) => eprintln!("error: {e}") }
        }
        Some("bench") if pos.len() >= 3 => {
            let root = std::path::Path::new(pos[1]);
            let t = Instant::now();
            let idx = scan::scan_new(root, pos[1]);
            let s = t.elapsed();
            println!("full scan: {} entries in {:.2?} ({:.0} entries/s)", idx.len(), s, idx.len() as f64 / s.as_secs_f64());
            let p = std::env::temp_dir().join("seekr-bench.idx");
            let t = Instant::now(); store::save(&idx, &p).unwrap(); println!("save: {:.2?}, {} MB", t.elapsed(), std::fs::metadata(&p).unwrap().len() >> 20);
            let t = Instant::now(); let loaded = store::load(&p).unwrap(); println!("load: {:.2?} ({} entries)", t.elapsed(), loaded.len());
            let t = Instant::now();
            let mut sink = scan::Sink::Own(DriveIndex::new(pos[1]));
            let st = scan::scan(root, &mut sink, Some(&loaded), &Default::default(), &Default::default());
            println!("re-check scan (nothing changed): {:.2?}, dirs read {} reused {}", t.elapsed(), st.dirs_read, st.dirs_reused);
            bench_queries(&idx, &pos[2..], opts);
        }
        Some("synth") if pos.len() >= 3 => {
            let n: usize = pos[1].parse().unwrap();
            let t = Instant::now();
            let idx = synth(n);
            println!("built {} synthetic entries in {:.2?}", idx.len(), t.elapsed());
            bench_queries(&idx, &pos[2..], opts);
        }
        _ => eprintln!("usage: seekr-cli search <root> <query> | bench <root> <query>... | synth <count> <query>..."),
    }
}

fn bench_queries(idx: &DriveIndex, qs: &[&String], opts: Opts) {
    for qt in qs {
        let q = match Query::parse(qt, opts) { Ok(q) => q, Err(e) => { println!("{qt:?}: {e}"); continue; } };
        let _ = q.run(idx); // warm
        let mut best = std::time::Duration::MAX; let mut n = 0;
        for _ in 0..5 { let t = Instant::now(); n = q.run(idx).len(); best = best.min(t.elapsed()); }
        println!("query {qt:?}: {n} results, best of 5 = {best:.2?}");
    }
}

fn synth(n: usize) -> DriveIndex {
    let words = ["report", "invoice", "holiday", "photo", "backup", "notes", "draft", "final", "data", "archive", "project", "meeting", "budget", "image", "video", "setup"];
    let exts = ["pdf", "docx", "jpg", "txt", "xlsx", "mp4", "zip", "exe", "json", "rs"];
    let mut idx = DriveIndex::new("S:\\");
    let mut dirs = vec![0u32];
    let mut x: u64 = 88172645463325252;
    let mut rnd = move || { x ^= x << 13; x ^= x >> 7; x ^= x << 17; x };
    while idx.entries.len() < n {
        let r = rnd();
        let parent = dirs[(r >> 8) as usize % dirs.len()];
        let w = |k: u64| words[(k as usize) % words.len()];
        if r % 9 == 0 {
            let id = idx.push(parent, &Child { name: format!("{}-{}", w(r >> 20), r % 1000), is_dir: true, size: 0, mtime: 1_700_000_000_000 });
            dirs.push(id);
        } else {
            let name = format!("{}-{}-{}.{}", w(r >> 24), w(r >> 32), (r >> 40) % 100000, exts[(r >> 50) as usize % exts.len()]);
            idx.push(parent, &Child { name, is_dir: false, size: (r >> 30) % 50_000_000, mtime: 1_600_000_000_000 + ((r >> 12) % 100_000_000) as i64 * 1000 });
        }
    }
    idx
}
