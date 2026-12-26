//! Live updates: a recursive folder watcher feeds changed folders into the index.
//! (ReadDirectoryChangesW on Windows.) Changed folders are re-listed and diffed against the index.
use crate::index::*;
use crate::manager::DriveState;
use crate::scan::{read_children, to_ms};
use notify::{RecommendedWatcher, RecursiveMode, Watcher};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc};
use std::time::Duration;

pub fn start(ds: Arc<DriveState>) -> Option<RecommendedWatcher> {
    let (tx, rx) = mpsc::channel::<notify::Result<notify::Event>>();
    let mut w = notify::recommended_watcher(tx).ok()?;
    w.watch(&ds.info.root, RecursiveMode::Recursive).ok()?;
    std::thread::spawn(move || {
        let mut dirty: HashSet<PathBuf> = HashSet::new();
        loop {
            match rx.recv_timeout(Duration::from_millis(400)) {
                Ok(Ok(ev)) => {
                    if matches!(ev.kind, notify::EventKind::Access(_)) { continue; }
                    for p in ev.paths { if let Some(par) = p.parent() { dirty.insert(par.to_path_buf()); } }
                }
                Ok(Err(_)) => {}
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    if !dirty.is_empty() { apply(&ds, &ds.info.root, std::mem::take(&mut dirty)); }
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
    });
    Some(w)
}

struct Old { id: u32, lower: String, is_dir: bool, size: u64, mtime: i64 }
enum Op { Remove(u32), Update(u32, u64, i64), Add(u32, Child, PathBuf) }

pub fn apply(ds: &DriveState, root: &Path, dirty: HashSet<PathBuf>) {
    if ds.scanning.load(std::sync::atomic::Ordering::Relaxed) { return; }
    // 1. resolve changed folders and gather what the index currently holds for them
    let mut slots: HashMap<u32, usize> = HashMap::new();
    let mut targets: Vec<(PathBuf, Vec<Old>)> = Vec::new();
    {
        let idx = ds.index.read().unwrap();
        let mut ids = Vec::new();
        for p in &dirty {
            let Ok(rel) = p.strip_prefix(root) else { continue };
            let comps: Vec<String> = rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
            if let Some(id) = idx.find_dir(&comps) { ids.push((id, p.clone())); }
        }
        for (id, p) in ids { if let std::collections::hash_map::Entry::Vacant(v) = slots.entry(id) { v.insert(targets.len()); targets.push((p, Vec::new())); } }
        let ids_of: Vec<u32> = { let mut v = vec![0; targets.len()]; for (&id, &s) in &slots { v[s] = id; } v };
        for (i, e) in idx.entries.iter().enumerate() {
            if e.is_deleted() { continue; }
            if let Some(&s) = slots.get(&e.parent) {
                targets[s].1.push(Old { id: i as u32, lower: lower_name(idx.name(i as u32)), is_dir: e.is_dir(), size: e.size, mtime: e.mtime });
            }
        }
        // keep ids alongside
        for (s, t) in targets.iter_mut().enumerate() { t.1.push(Old { id: ids_of[s], lower: String::new(), is_dir: true, size: 0, mtime: -1 }); }
    }
    // 2. list the folders on disk and diff
    let mut ops = Vec::new();
    let mut dir_updates = Vec::new();
    for (path, mut old) in targets {
        let me = old.pop().unwrap().id; // sentinel carries the folder id
        let listing = read_children(&path);
        let mut by_name: HashMap<String, Old> = old.into_iter().map(|o| (o.lower.clone(), o)).collect();
        for c in listing {
            match by_name.remove(&lower_name(&c.name)) {
                Some(o) if o.is_dir == c.is_dir => { if !c.is_dir && (o.size != c.size || o.mtime != c.mtime) { ops.push(Op::Update(o.id, c.size, c.mtime)); } else if c.is_dir && o.mtime != c.mtime { ops.push(Op::Update(o.id, 0, c.mtime)); } }
                Some(o) => { ops.push(Op::Remove(o.id)); let p = path.join(&c.name); ops.push(Op::Add(me, c, p)); }
                None => { let p = path.join(&c.name); ops.push(Op::Add(me, c, p)); }
            }
        }
        for (_, o) in by_name { ops.push(Op::Remove(o.id)); }
        dir_updates.push((me, to_ms(std::fs::metadata(&path).and_then(|m| m.modified()))));
    }
    if ops.is_empty() && dir_updates.is_empty() { return; }
    // 3. apply
    let mut idx = ds.index.write().unwrap();
    let mut removed_dir = false;
    for op in ops {
        match op {
            Op::Remove(id) => { if (id as usize) < idx.entries.len() { removed_dir |= idx.entries[id as usize].is_dir(); idx.mark_deleted(id); } }
            Op::Update(id, size, mtime) => { if let Some(e) = idx.entries.get_mut(id as usize) { e.size = size; e.mtime = mtime; } }
            Op::Add(parent, c, path) => { let id = idx.push(parent, &c); if c.is_dir { add_subtree(&mut idx, id, &path); } }
        }
    }
    if removed_dir { idx.propagate_deleted(); }
    for (id, m) in dir_updates { if let Some(e) = idx.entries.get_mut(id as usize) { e.mtime = m; } }
    ds.dirty.store(true, std::sync::atomic::Ordering::Relaxed);
}

fn add_subtree(idx: &mut DriveIndex, dir: u32, path: &Path) {
    let mut stack = vec![(dir, path.to_path_buf())];
    while let Some((id, p)) = stack.pop() {
        for c in read_children(&p) {
            let cid = idx.push(id, &c);
            if c.is_dir { stack.push((cid, p.join(&c.name))); }
        }
    }
}
