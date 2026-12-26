//! Parallel, level-by-level directory scanner.
//! Each level of the tree is read in parallel; results are appended to the index
//! after every level so searches see partial results while the scan runs.
//! With a saved index ("prior"), directories whose modified time is unchanged are
//! not read again: their children are copied from the saved index.
use crate::index::*;
use rayon::prelude::*;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::RwLock;
use std::time::SystemTime;

pub fn to_ms(t: std::io::Result<SystemTime>) -> i64 {
    match t.ok().and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok()) {
        Some(d) => d.as_millis() as i64,
        None => 0,
    }
}

#[cfg(windows)]
fn is_reparse(md: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    md.file_attributes() & 0x400 != 0
}
#[cfg(not(windows))]
fn is_reparse(_: &std::fs::Metadata) -> bool { false }

/// Read one directory. Symlinks/junctions are listed but never followed.
pub fn read_children(dir: &Path) -> Vec<Child> {
    let rd = match std::fs::read_dir(dir) { Ok(r) => r, Err(_) => return Vec::new() };
    let mut out = Vec::new();
    for ent in rd.flatten() {
        let md = match ent.metadata() { Ok(m) => m, Err(_) => continue };
        let link = ent.file_type().map(|t| t.is_symlink()).unwrap_or(false) || is_reparse(&md);
        out.push(Child {
            name: ent.file_name().to_string_lossy().into_owned(),
            is_dir: md.is_dir() && !link,
            size: if md.is_dir() { 0 } else { md.len() },
            mtime: to_ms(md.modified()),
        });
    }
    out
}

pub enum Sink<'a> { Shared(&'a RwLock<DriveIndex>), Own(DriveIndex) }
impl<'a> Sink<'a> {
    fn with<R>(&mut self, f: impl FnOnce(&mut DriveIndex) -> R) -> R {
        match self { Sink::Shared(l) => f(&mut l.write().unwrap()), Sink::Own(i) => f(i) }
    }
}

struct Item { id: u32, path: PathBuf, mtime: i64, prior: Option<u32> }

pub struct Stats { pub dirs_read: u64, pub dirs_reused: u64 }

/// Scan `root` into `sink` (which must already hold the root entry at id 0, with no children).
/// `prior` is a saved index of the same root used to skip unchanged directories.
pub fn scan(root: &Path, sink: &mut Sink, prior: Option<&DriveIndex>, progress: &AtomicU64, cancel: &AtomicBool) -> Stats {
    let adj = prior.map(|p| p.adjacency());
    let root_m = to_ms(std::fs::metadata(root).and_then(|m| m.modified()));
    sink.with(|i| i.entries[0].mtime = root_m);
    let mut frontier = vec![Item { id: 0, path: root.to_path_buf(), mtime: root_m, prior: prior.map(|_| 0) }];
    let (mut read, mut reused) = (0u64, 0u64);

    while !frontier.is_empty() && !cancel.load(Ordering::Relaxed) {
        let listed: Vec<(Vec<Child>, bool)> = frontier.par_iter().map(|it| {
            if let (Some(p), Some((start, list)), Some(pid)) = (prior, adj.as_ref(), it.prior) {
                if p.entries[pid as usize].mtime == it.mtime && it.mtime != 0 {
                    // unchanged folder: reuse its listing, but sub-folders need a fresh timestamp
                    // (a change deeper down does not touch this folder's own time) and may be gone
                    let kids = list[start[pid as usize] as usize..start[pid as usize + 1] as usize].iter().filter_map(|&c| {
                        let e = &p.entries[c as usize];
                        let mut mtime = e.mtime;
                        if e.is_dir() {
                            match std::fs::metadata(it.path.join(p.name(c))) { Ok(m) if m.is_dir() => mtime = to_ms(m.modified()), _ => return None }
                        }
                        Some(Child { name: p.name(c).to_string(), is_dir: e.is_dir(), size: e.size, mtime })
                    }).collect();
                    return (kids, true);
                }
            }
            (read_children(&it.path), false)
        }).collect();

        let mut next = Vec::new();
        sink.with(|idx| {
            for (it, (kids, was_reused)) in frontier.iter().zip(listed) {
                if was_reused { reused += 1 } else { read += 1 }
                // saved children by lowercase name, to carry the prior id of sub-directories
                let prior_kids: Option<std::collections::HashMap<String, u32>> = match (prior, adj.as_ref(), it.prior) {
                    (Some(p), Some((s, l)), Some(pid)) => Some(
                        l[s[pid as usize] as usize..s[pid as usize + 1] as usize].iter()
                            .filter(|&&c| p.entries[c as usize].is_dir())
                            .map(|&c| (lower_name(p.name(c)), c)).collect()),
                    _ => None,
                };
                for c in &kids {
                    let id = idx.push(it.id, c);
                    if c.is_dir {
                        let pr = prior_kids.as_ref().and_then(|m| m.get(&lower_name(&c.name)).copied());
                        next.push(Item { id, path: it.path.join(&c.name), mtime: c.mtime, prior: pr });
                    }
                }
            }
            progress.store(idx.entries.len() as u64, Ordering::Relaxed);
        });
        frontier = next;
    }
    Stats { dirs_read: read, dirs_reused: reused }
}

/// Fresh index for a root (used by tests, CLI and the manager).
pub fn scan_new(root: &Path, display: &str) -> DriveIndex {
    let mut sink = Sink::Own(DriveIndex::new(display));
    scan(root, &mut sink, None, &AtomicU64::new(0), &AtomicBool::new(false));
    match sink { Sink::Own(i) => i, _ => unreachable!() }
}
