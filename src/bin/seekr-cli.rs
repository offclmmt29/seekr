//! Command-line interface and speed test.
//!   seekr-cli drives                          list the connected drives
//!   seekr-cli search <folder> <query> [--case] [--path] [--regex]
//!   seekr-cli bench <folder> <query>...       time a full scan, saving, loading, re-checking and searches
use seekr_engine::index::DriveIndex;
use seekr_engine::query::{Opts, Query};
use seekr_engine::{drives, scan, store};
use std::path::Path;
use std::time::{Duration, Instant};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let flag = |f: &str| args.iter().any(|a| a == f);
    let pos: Vec<&String> = args.iter().filter(|a| !a.starts_with("--")).collect();
    let opts = Opts { case: flag("--case"), path: flag("--path"), regex: flag("--regex") };
    match pos.first().map(|s| s.as_str()) {
        Some("drives") => {
            for d in drives::detect() {
                println!("{}  {}  {}  {}  {} bytes  key {}", d.id, d.fs, if d.removable { "removable" } else { "fixed" }, d.label, d.total_bytes, d.key);
            }
        }
        Some("search") if pos.len() >= 3 => {
            let idx = scan::scan_new(Path::new(pos[1]), pos[1]);
            match Query::parse(pos[2], opts) {
                Ok(q) => {
                    let hits = q.run(&idx);
                    for &i in hits.iter().take(50) { println!("{}", idx.full_path(i)); }
                    if hits.len() > 50 { println!("... and {} more", hits.len() - 50); }
                }
                Err(e) => eprintln!("error: {e}"),
            }
        }
        Some("bench") if pos.len() >= 3 => bench(Path::new(pos[1]), &pos[2..], opts),
        Some("update-check") => {
            let u = seekr_engine::update::Updater::new(std::env::temp_dir().join("seekr-cli-update"), seekr_engine::update::default_api());
            u.check_now();
            println!("{:?}", u.info());
        }
        Some("update-download") if pos.len() >= 2 => {
            let u = seekr_engine::update::Updater::new(std::path::PathBuf::from(pos[1]), seekr_engine::update::default_api());
            match u.check_anyway().and_then(|i| { println!("latest release: {} ({} bytes)", i.latest, i.size); u.download_now() }) {
                Ok(p) => println!("downloaded and checked: {} ({} bytes)", p.display(), std::fs::metadata(&p).map_or(0, |m| m.len())),
                Err(e) => { eprintln!("update failed: {e}"); std::process::exit(1) }
            }
        }
        _ => eprintln!("usage: seekr-cli update-check | update-download <folder> | seekr-cli drives | search <folder> <query> | bench <folder> <query>..."),
    }
}

fn bench(root: &Path, queries: &[&String], opts: Opts) {
    let display = root.to_string_lossy().into_owned();
    let t = Instant::now();
    let idx = scan::scan_new(root, &display);
    let took = t.elapsed();
    println!("full scan of {display}: {} entries in {took:.2?} ({:.0} entries/s)", idx.len(), idx.len() as f64 / took.as_secs_f64());

    let file = std::env::temp_dir().join("seekr-bench.idx");
    let t = Instant::now();
    store::save(&idx, &file).unwrap();
    println!("save: {:.2?}, {} MB", t.elapsed(), std::fs::metadata(&file).map_or(0, |m| m.len() >> 20));
    let t = Instant::now();
    let loaded = store::load(&file).unwrap();
    println!("load: {:.2?} ({} entries)", t.elapsed(), loaded.len());

    let t = Instant::now();
    let mut target = scan::Target::Own(DriveIndex::new(&display));
    let st = scan::scan(root, &mut target, Some(&loaded), &Default::default(), &Default::default(), &Default::default());
    println!("re-check with saved index: {:.2?} (folders read {}, reused {})", t.elapsed(), st.read, st.reused);
    let _ = std::fs::remove_file(&file);

    for text in queries {
        match Query::parse(text, opts) {
            Err(e) => println!("query {text:?}: {e}"),
            Ok(q) => {
                let _ = q.run(&idx);
                let (mut best, mut n) = (Duration::MAX, 0);
                for _ in 0..5 {
                    let t = Instant::now();
                    n = q.run(&idx).len();
                    best = best.min(t.elapsed());
                }
                println!("query {text:?}: {n} results, best of 5 = {best:.2?}");
            }
        }
    }
}
