//! Scanning a drive.
//!
//! The folder tree is read one level at a time, and every level is read in parallel.
//! After each level the new entries are appended to the index, so searches already see
//! partial results while the scan is still running.
//!
//! With a saved index (`prior`), a folder whose modified time has not changed is not read
//! again: its list is copied from the saved index. That is the quick re-check.
use crate::index::*;
use rayon::prelude::*;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::RwLock;
use std::time::SystemTime;

pub fn ms(t: std::io::Result<SystemTime>) -> i64 {
    t.ok()
        .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_millis() as i64)
}

#[cfg(windows)]
fn is_reparse_point(md: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    md.file_attributes() & 0x400 != 0
}
#[cfg(not(windows))]
fn is_reparse_point(_: &std::fs::Metadata) -> bool { false }

/// List one folder. Links and junctions are listed but never followed.
pub fn list_folder(dir: &Path) -> Vec<Child> {
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut out = Vec::new();
    for ent in rd.flatten() {
        let Ok(md) = ent.metadata() else { continue };
        let link = ent.file_type().map_or(false, |t| t.is_symlink()) || is_reparse_point(&md);
        let is_dir = md.is_dir() && !link;
        // On NTFS the time a parent lists for a folder can be an out-of-date copy, so a folder's
        // time is always read from the folder itself. That keeps it comparable with the later
        // re-check, which reads it the same way.
        let mtime = if is_dir { std::fs::metadata(ent.path()).map_or_else(|_| ms(md.modified()), |m| ms(m.modified())) } else { ms(md.modified()) };
        out.push(Child {
            name: ent.file_name().to_string_lossy().into_owned(),
            is_dir,
            size: if md.is_dir() { 0 } else { md.len() },
            mtime,
        });
    }
    out
}

/// Where a scan puts its entries: straight into the live index, or into a private copy.
pub enum Target<'a> {
    Live(&'a RwLock<DriveIndex>),
    Own(DriveIndex),
}

impl Target<'_> {
    fn edit<R>(&mut self, f: impl FnOnce(&mut DriveIndex) -> R) -> R {
        match self {
            Target::Live(l) => f(&mut l.write().unwrap()),
            Target::Own(i) => f(i),
        }
    }
}

struct Work {
    id: u32,
    path: PathBuf,
    mtime: i64,
    saved_id: Option<u32>,
}

pub struct Stats {
    pub read: u64,
    pub reused: u64,
}

/// Scan `root` into `target`, whose entry 0 must be the (still empty) root.
/// Reading folders is mostly waiting for the disk, so many more reads than cores are kept in flight.
fn pool() -> &'static rayon::ThreadPool {
    static POOL: std::sync::OnceLock<rayon::ThreadPool> = std::sync::OnceLock::new();
    POOL.get_or_init(|| {
        let cores = std::thread::available_parallelism().map_or(4, |n| n.get());
        rayon::ThreadPoolBuilder::new().num_threads((cores * 4).clamp(16, 64)).build().expect("scan thread pool")
    })
}

/// True when `path` is one of the excluded folders or inside one. Case is ignored and `/` equals `\`.
pub fn is_excluded(path: &Path, excluded: &[String]) -> bool {
    if excluded.is_empty() { return false; }
    let norm = |s: &str| s.replace('/', "\\").trim_end_matches('\\').to_lowercase();
    let p = norm(&path.to_string_lossy());
    excluded.iter().any(|e| {
        let e = norm(e);
        !e.is_empty() && (p == e || (p.starts_with(&e) && p[e.len()..].starts_with('\\')))
    })
}

/// `current` is told which folder the scan is in, for the status bar.
pub fn scan(root: &Path, target: &mut Target, prior: Option<&DriveIndex>, progress: &AtomicU64, current: &std::sync::Mutex<String>, cancel: &AtomicBool) -> Stats {
    scan_excluding(root, target, prior, progress, current, cancel, &[])
}

/// Like `scan`, but folders in `excluded` (and everything inside them) are left out.
pub fn scan_excluding(root: &Path, target: &mut Target, prior: Option<&DriveIndex>, progress: &AtomicU64, current: &std::sync::Mutex<String>, cancel: &AtomicBool, excluded: &[String]) -> Stats {
    let table = prior.map(|p| p.children_table());
    let root_time = ms(std::fs::metadata(root).and_then(|m| m.modified()));
    target.edit(|i| i.entries[0].mtime = root_time);
    let mut level = vec![Work { id: 0, path: root.to_path_buf(), mtime: root_time, saved_id: prior.map(|_| 0) }];
    let mut stats = Stats { read: 0, reused: 0 };

    while !level.is_empty() && !cancel.load(Ordering::Relaxed) {
        if let Some(w) = level.first() { *current.lock().unwrap() = w.path.to_string_lossy().into_owned(); }
        let listed: Vec<(Vec<Child>, bool)> = pool().install(|| level
            .par_iter()
            .map(|w| {
                if let (Some(p), Some((start, list)), Some(sid)) = (prior, table.as_ref(), w.saved_id) {
                    if w.mtime != 0 && p.entries[sid as usize].mtime == w.mtime {
                        // Unchanged folder: reuse the saved list. Sub-folders still get a fresh
                        // timestamp, because a change deeper down does not touch this folder.
                        let kids = list[start[sid as usize] as usize..start[sid as usize + 1] as usize]
                            .iter()
                            .filter_map(|&c| {
                                let e = &p.entries[c as usize];
                                let mut mtime = e.mtime;
                                if e.is_dir() {
                                    match std::fs::metadata(w.path.join(p.name(c))) {
                                        Ok(m) if m.is_dir() => mtime = ms(m.modified()),
                                        _ => return None, // gone
                                    }
                                }
                                Some(Child { name: p.name(c).to_string(), is_dir: e.is_dir(), size: e.size, mtime })
                            })
                            .collect();
                        return (kids, true);
                    }
                }
                (list_folder(&w.path), false)
            })
            .collect());

        let mut next = Vec::new();
        target.edit(|idx| {
            for (w, (kids, reused)) in level.iter().zip(listed) {
                if reused { stats.reused += 1 } else { stats.read += 1 }
                // saved sub-folders of this folder by name, so they can be matched up again
                let saved_dirs: Option<HashMap<String, u32>> = match (prior, table.as_ref(), w.saved_id) {
                    (Some(p), Some((s, l)), Some(sid)) => Some(
                        l[s[sid as usize] as usize..s[sid as usize + 1] as usize]
                            .iter()
                            .filter(|&&c| p.entries[c as usize].is_dir())
                            .map(|&c| (fold(p.name(c)), c))
                            .collect(),
                    ),
                    _ => None,
                };
                for c in &kids {
                    if c.is_dir && is_excluded(&w.path.join(&c.name), excluded) { continue; }
                    let id = idx.push(w.id, c);
                    if c.is_dir {
                        let saved_id = saved_dirs.as_ref().and_then(|m| m.get(&fold(&c.name)).copied());
                        next.push(Work { id, path: w.path.join(&c.name), mtime: c.mtime, saved_id });
                    }
                }
            }
            progress.store(idx.entries.len() as u64, Ordering::Relaxed);
        });
        level = next;
    }
    stats
}

/// A fresh index of `root` (used by the command-line tool and the tests).
pub fn scan_new(root: &Path, display: &str) -> DriveIndex {
    let mut target = Target::Own(DriveIndex::new(display));
    scan(root, &mut target, None, &AtomicU64::new(0), &std::sync::Mutex::new(String::new()), &AtomicBool::new(false));
    match target {
        Target::Own(i) => i,
        Target::Live(_) => unreachable!(),
    }
}
