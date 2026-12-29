//! Live updates while a drive is connected.
//!
//! A folder watcher (ReadDirectoryChangesW on Windows) reports where something changed.
//! Changes are collected for a short moment, then each changed folder is listed again and
//! compared with the index.
use crate::index::*;
use crate::manager::DriveState;
use crate::scan::{is_excluded, list_folder, ms};
use notify::{RecommendedWatcher, RecursiveMode, Watcher};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{mpsc, Arc};
use std::time::Duration;

/// Start watching a drive. Dropping the returned watcher stops it.
pub fn watch(drive: Arc<DriveState>) -> Option<RecommendedWatcher> {
    let (tx, rx) = mpsc::channel::<notify::Result<notify::Event>>();
    let mut watcher = notify::recommended_watcher(tx).ok()?;
    watcher.watch(&drive.info.root, RecursiveMode::Recursive).ok()?;
    std::thread::spawn(move || {
        let mut changed: HashSet<PathBuf> = HashSet::new();
        loop {
            match rx.recv_timeout(Duration::from_millis(400)) {
                Ok(Ok(ev)) => {
                    if matches!(ev.kind, notify::EventKind::Access(_)) { continue; }
                    for p in ev.paths {
                        if let Some(folder) = p.parent() { changed.insert(folder.to_path_buf()); }
                    }
                }
                Ok(Err(_)) => {}
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    if !changed.is_empty() { apply(&drive, std::mem::take(&mut changed)); }
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
    });
    Some(watcher)
}

struct Known { id: u32, folded: String, is_dir: bool, size: u64, mtime: i64 }

enum Change {
    Remove(u32),
    Update(u32, u64, i64),
    Add(u32, Child, PathBuf),
}

/// Bring the index up to date for the given changed folders.
pub fn apply(drive: &DriveState, changed: HashSet<PathBuf>) {
    if drive.scanning.load(Ordering::Relaxed) { return; }
    let root = &drive.info.root;
    let excluded = drive.excluded.read().unwrap().clone();
    let changed: HashSet<PathBuf> = changed.into_iter().filter(|p| !is_excluded(p, &excluded)).collect();

    // 1. find the folders in the index and note what the index holds for them
    let mut folders: Vec<(u32, PathBuf, Vec<Known>)> = Vec::new();
    {
        let idx = drive.index.read().unwrap();
        let mut slot: HashMap<u32, usize> = HashMap::new();
        for p in &changed {
            let Ok(rel) = p.strip_prefix(root) else { continue };
            let comps: Vec<String> = rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
            if let Some(id) = idx.find_dir(&comps) {
                if let std::collections::hash_map::Entry::Vacant(v) = slot.entry(id) {
                    v.insert(folders.len());
                    folders.push((id, p.clone(), Vec::new()));
                }
            }
        }
        for (i, e) in idx.entries.iter().enumerate() {
            if e.is_gone() { continue; }
            if let Some(&s) = slot.get(&e.parent) {
                folders[s].2.push(Known { id: i as u32, folded: fold(idx.name(i as u32)), is_dir: e.is_dir(), size: e.size, mtime: e.mtime });
            }
        }
    }

    // 2. list each folder on disk and compare
    let mut changes = Vec::new();
    let mut folder_times = Vec::new();
    for (folder_id, path, known) in folders {
        let mut by_name: HashMap<String, Known> = known.into_iter().map(|k| (k.folded.clone(), k)).collect();
        for c in list_folder(&path) {
            let add = |changes: &mut Vec<Change>, c: Child| {
                let p = path.join(&c.name);
                changes.push(Change::Add(folder_id, c, p));
            };
            match by_name.remove(&fold(&c.name)) {
                Some(k) if k.is_dir == c.is_dir => {
                    if k.mtime != c.mtime || (!c.is_dir && k.size != c.size) { changes.push(Change::Update(k.id, c.size, c.mtime)); }
                }
                Some(k) => { changes.push(Change::Remove(k.id)); add(&mut changes, c); }
                None => add(&mut changes, c),
            }
        }
        for (_, k) in by_name { changes.push(Change::Remove(k.id)); }
        folder_times.push((folder_id, ms(std::fs::metadata(&path).and_then(|m| m.modified()))));
    }
    if changes.is_empty() && folder_times.is_empty() { return; }

    // 3. apply
    let mut idx = drive.index.write().unwrap();
    let mut removed_folder = false;
    for ch in changes {
        match ch {
            Change::Remove(id) => {
                if (id as usize) < idx.entries.len() {
                    removed_folder |= idx.entries[id as usize].is_dir();
                    idx.mark_gone(id);
                }
            }
            Change::Update(id, size, mtime) => {
                if let Some(e) = idx.entries.get_mut(id as usize) { e.size = size; e.mtime = mtime; }
            }
            Change::Add(_, c, path) if c.is_dir && is_excluded(&path, &excluded) => {}
            Change::Add(parent, c, path) => {
                let id = idx.push(parent, &c);
                if c.is_dir { add_below(&mut idx, id, &path, &excluded); }
            }
        }
    }
    if removed_folder { idx.spread_gone(); }
    for (id, m) in folder_times {
        if let Some(e) = idx.entries.get_mut(id as usize) { e.mtime = m; }
    }
    drive.unsaved.store(true, Ordering::Relaxed);
    drive.rev.fetch_add(1, Ordering::Relaxed);
}

/// A folder that appeared (created, copied or moved in) is read completely.
fn add_below(idx: &mut DriveIndex, folder: u32, path: &Path, excluded: &[String]) {
    let mut todo = vec![(folder, path.to_path_buf())];
    while let Some((id, p)) = todo.pop() {
        for c in list_folder(&p) {
            if c.is_dir && is_excluded(&p.join(&c.name), excluded) { continue; }
            let cid = idx.push(id, &c);
            if c.is_dir { todo.push((cid, p.join(&c.name))); }
        }
    }
}
