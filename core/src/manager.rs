//! Ties it together: drive detection, per-drive indexing, saved indexes, live updates, search.
use crate::drives::{self, DriveInfo};
use crate::index::*;
use crate::query::{Opts, Query};
use crate::{live, scan, store};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Bookmark { pub name: String, pub query: String }

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Settings {
    pub auto_include: bool,
    /// Drives switched off by the user (by drive key).
    pub disabled: Vec<String>,
    pub bookmarks: Vec<Bookmark>,
    /// Off by default. Listens on 127.0.0.1 only.
    pub http_enabled: bool,
    pub http_port: u16,
}
impl Default for Settings {
    fn default() -> Self { Settings { auto_include: true, disabled: vec![], bookmarks: vec![], http_enabled: false, http_port: 8080 } }
}

pub struct DriveState {
    pub info: DriveInfo,
    pub index: RwLock<DriveIndex>,
    pub connected: AtomicBool,
    pub scanning: AtomicBool,
    pub progress: AtomicU64,
    /// Entry count of the last saved index, used to estimate scan progress (0 = unknown).
    pub estimate: AtomicU64,
    pub dirty: AtomicBool,
    pub cancel: AtomicBool,
    pub watcher: Mutex<Option<notify::RecommendedWatcher>>,
    pub live: AtomicBool,
}

#[derive(Serialize, Clone, Debug)]
pub struct DriveStatus {
    pub key: String, pub id: String, pub label: String, pub fs: String, pub removable: bool,
    pub total_bytes: u64, pub files: u64, pub enabled: bool, pub connected: bool,
    pub state: String, // "up_to_date" | "indexing" | "disconnected" | "off"
    pub percent: Option<u32>, pub method: String,
}

#[derive(Serialize, Clone, Debug)]
pub struct Row { pub name: String, pub path: String, pub drive: String, pub fs: String, pub size: i64, pub mtime: i64, pub is_dir: bool }

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SortKey { Name, Path, Drive, Size, Date }

pub struct Seekr {
    pub data_dir: PathBuf,
    pub drives: RwLock<Vec<Arc<DriveState>>>,
    pub settings: RwLock<Settings>,
    /// Latest result list: (drive slot, entry id).
    results: Mutex<Vec<(u16, u32)>>,
    stop: AtomicBool,
}

impl Seekr {
    pub fn new(data_dir: PathBuf) -> Arc<Seekr> {
        let _ = std::fs::create_dir_all(&data_dir);
        let settings = std::fs::read(data_dir.join("settings.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        Arc::new(Seekr { data_dir, drives: RwLock::new(vec![]), settings: RwLock::new(settings), results: Mutex::new(vec![]), stop: AtomicBool::new(false) })
    }

    pub fn save_settings(&self) {
        if let Ok(b) = serde_json::to_vec_pretty(&*self.settings.read().unwrap()) { let _ = std::fs::write(self.data_dir.join("settings.json"), b); }
    }

    fn index_path(&self, key: &str) -> PathBuf { self.data_dir.join(format!("index-{}.bin", key.replace(|c: char| !c.is_ascii_alphanumeric() && c != '-', "_"))) }

    /// Start watching for drives being plugged in and removed (polls every 2 seconds).
    pub fn start(self: &Arc<Self>) {
        let me = self.clone();
        std::thread::spawn(move || {
            let mut last_save = Instant::now();
            while !me.stop.load(Ordering::Relaxed) {
                me.refresh_drives();
                if last_save.elapsed() > Duration::from_secs(60) { me.save_dirty(); last_save = Instant::now(); }
                std::thread::sleep(Duration::from_secs(2));
            }
        });
    }

    pub fn shutdown(&self) { self.stop.store(true, Ordering::Relaxed); self.save_dirty(); self.save_settings(); }

    pub fn save_dirty(&self) {
        for d in self.drives.read().unwrap().iter() {
            if d.dirty.swap(false, Ordering::Relaxed) && !d.scanning.load(Ordering::Relaxed) {
                let _ = store::save(&d.index.read().unwrap(), &self.index_path(&d.info.key));
            }
        }
    }

    pub fn refresh_drives(self: &Arc<Self>) { self.sync_drives(drives::detect()); }

    /// Reconcile the known drives with the list of currently connected ones.
    pub fn sync_drives(self: &Arc<Self>, found: Vec<DriveInfo>) {
        let (auto, disabled) = { let s = self.settings.read().unwrap(); (s.auto_include, s.disabled.clone()) };
        let known: Vec<Arc<DriveState>> = self.drives.read().unwrap().clone();
        // unplugged
        for d in &known {
            if d.connected.load(Ordering::Relaxed) && !found.iter().any(|f| f.key == d.info.key && f.root == d.info.root) { self.disconnect(d); }
        }
        // plugged in (or switched on)
        for f in found {
            let off = disabled.contains(&f.key);
            let existing = known.iter().find(|d| d.info.key == f.key && d.info.root == f.root).cloned();
            match existing {
                Some(d) => {
                    if !d.connected.load(Ordering::Relaxed) && !off { self.connect(&d); }
                    else if d.connected.load(Ordering::Relaxed) && off { self.disconnect(&d); }
                }
                None => {
                    // same volume under a new letter: drop the old entry, its saved index is reused
                    self.drives.write().unwrap().retain(|d| d.info.key != f.key);
                    let d = Arc::new(DriveState {
                        info: f.clone(), index: RwLock::new(DriveIndex::new(&f.root.to_string_lossy())), connected: AtomicBool::new(false),
                        scanning: AtomicBool::new(false), progress: AtomicU64::new(0), estimate: AtomicU64::new(0), dirty: AtomicBool::new(false),
                        cancel: AtomicBool::new(false), watcher: Mutex::new(None), live: AtomicBool::new(false),
                    });
                    self.drives.write().unwrap().push(d.clone());
                    if auto && !off { self.connect(&d); }
                }
            }
        }
    }

    fn disconnect(&self, d: &Arc<DriveState>) {
        d.connected.store(false, Ordering::Relaxed);
        d.cancel.store(true, Ordering::Relaxed);
        *d.watcher.lock().unwrap() = None;
        d.live.store(false, Ordering::Relaxed);
        if !d.scanning.load(Ordering::Relaxed) && d.dirty.swap(false, Ordering::Relaxed) {
            let _ = store::save(&d.index.read().unwrap(), &self.index_path(&d.info.key));
        }
    }

    fn connect(self: &Arc<Self>, d: &Arc<DriveState>) {
        if d.scanning.swap(true, Ordering::SeqCst) { return; }
        d.connected.store(true, Ordering::Relaxed);
        d.cancel.store(false, Ordering::Relaxed);
        let (me, d) = (self.clone(), d.clone());
        std::thread::spawn(move || me.index_drive(&d));
    }

    /// Load the saved index (instant results), then re-check it, or scan from scratch.
    fn index_drive(self: &Arc<Self>, d: &Arc<DriveState>) {
        let path = self.index_path(&d.info.key);
        let root_name = d.info.root.to_string_lossy().into_owned();
        let saved = store::load(&path).ok().filter(|i| i.name(0) == root_name);
        if let Some(s) = saved {
            d.estimate.store(s.len() as u64, Ordering::Relaxed);
            *d.index.write().unwrap() = s;
        } else if d.index.read().unwrap().entries.len() > 1 {
            // reconnected within this run: keep what we have and re-check it
        } else {
            *d.index.write().unwrap() = DriveIndex::new(&root_name);
        }
        d.progress.store(0, Ordering::Relaxed);
        let had_prior = d.index.read().unwrap().entries.len() > 1;
        let finished = if had_prior {
            let mut sink = scan::Sink::Own(DriveIndex::new(&root_name));
            let g = d.index.read().unwrap();
            scan::scan(&d.info.root, &mut sink, Some(&g), &d.progress, &d.cancel);
            drop(g);
            if d.cancel.load(Ordering::Relaxed) { false } else { if let scan::Sink::Own(i) = sink { *d.index.write().unwrap() = i; } true }
        } else {
            let mut sink = scan::Sink::Shared(&d.index);
            scan::scan(&d.info.root, &mut sink, None, &d.progress, &d.cancel);
            !d.cancel.load(Ordering::Relaxed)
        };
        if finished {
            let _ = store::save(&d.index.read().unwrap(), &path);
            d.estimate.store(0, Ordering::Relaxed);
            d.scanning.store(false, Ordering::SeqCst);
            if d.connected.load(Ordering::Relaxed) {
                let w = live::start(d.clone());
                d.live.store(w.is_some(), Ordering::Relaxed);
                *d.watcher.lock().unwrap() = w;
            }
        } else {
            d.scanning.store(false, Ordering::SeqCst);
        }
    }

    pub fn set_drive_enabled(self: &Arc<Self>, key: &str, on: bool) {
        { let mut s = self.settings.write().unwrap(); s.disabled.retain(|k| k != key); if !on { s.disabled.push(key.to_string()); } }
        self.save_settings();
        self.refresh_drives();
    }

    /// Throw away every saved index and scan everything again.
    pub fn rebuild(self: &Arc<Self>) {
        let old: Vec<Arc<DriveState>> = std::mem::take(&mut *self.drives.write().unwrap());
        for d in &old { self.disconnect(d); let _ = std::fs::remove_file(self.index_path(&d.info.key)); }
        self.results.lock().unwrap().clear();
        self.refresh_drives();
    }

    pub fn statuses(&self) -> Vec<DriveStatus> {
        let disabled = self.settings.read().unwrap().disabled.clone();
        self.drives.read().unwrap().iter().map(|d| {
            let connected = d.connected.load(Ordering::Relaxed);
            let scanning = d.scanning.load(Ordering::Relaxed);
            let enabled = !disabled.contains(&d.info.key);
            let est = d.estimate.load(Ordering::Relaxed);
            let percent = if scanning && est > 0 { Some(((d.progress.load(Ordering::Relaxed) * 100 / est).min(99)) as u32) } else { None };
            let state = if !enabled { "off" } else if !connected { "disconnected" } else if scanning { "indexing" } else { "up_to_date" };
            let method = match (d.info.fs.to_ascii_lowercase().as_str(), d.live.load(Ordering::Relaxed)) {
                (_, false) if !scanning => "Saved index".to_string(),
                ("ntfs", _) => "Parallel scan + saved index + folder watch".to_string(),
                _ => "Saved index + folder watch".to_string(),
            };
            DriveStatus { key: d.info.key.clone(), id: d.info.id.clone(), label: d.info.label.clone(), fs: d.info.fs.clone(), removable: d.info.removable,
                total_bytes: d.info.total_bytes, files: d.index.read().unwrap().len() as u64, enabled, connected, state: state.into(), percent, method }
        }).collect()
    }

    /// Run a search over every connected drive and remember the result list. Returns the number of results.
    pub fn search(&self, text: &str, opts: Opts, key: SortKey, descending: bool) -> Result<usize, String> {
        let q = Query::parse(text, opts)?;
        let ds: Vec<Arc<DriveState>> = self.drives.read().unwrap().iter().filter(|d| d.connected.load(Ordering::Relaxed)).cloned().collect();
        let slots: Vec<u16> = ds.iter().map(|d| self.slot_of(d)).collect();
        let mut hits: Vec<(u16, u32)> = Vec::new();
        for (d, slot) in ds.iter().zip(&slots) {
            let idx = d.index.read().unwrap();
            if q.is_empty() { hits.extend((1..idx.entries.len() as u32).filter(|&i| !idx.entries[i as usize].is_deleted()).map(|i| (*slot, i))); }
            else { hits.extend(q.run(&idx).into_iter().map(|i| (*slot, i))); }
        }
        self.sort(&mut hits, key, descending);
        let n = hits.len();
        *self.results.lock().unwrap() = hits;
        Ok(n)
    }

    fn slot_of(&self, d: &Arc<DriveState>) -> u16 { self.drives.read().unwrap().iter().position(|x| Arc::ptr_eq(x, d)).unwrap_or(0) as u16 }

    pub fn sort(&self, hits: &mut [(u16, u32)], key: SortKey, desc: bool) {
        let ds = self.drives.read().unwrap().clone();
        let guards: Vec<_> = ds.iter().map(|d| d.index.read().unwrap()).collect();
        match key {
            SortKey::Size => hits.par_sort_unstable_by_key(|&(s, i)| guards[s as usize].entries.get(i as usize).map_or(0, |e| e.size)),
            SortKey::Date => hits.par_sort_unstable_by_key(|&(s, i)| guards[s as usize].entries.get(i as usize).map_or(0, |e| e.mtime)),
            SortKey::Drive => hits.par_sort_by_key(|&(s, i)| (ds[s as usize].info.id.clone(), guards[s as usize].lower_bytes_safe(i).to_vec())),
            SortKey::Name => hits.par_sort_unstable_by(|a, b| guards[a.0 as usize].lower_bytes_safe(a.1).cmp(guards[b.0 as usize].lower_bytes_safe(b.1))),
            SortKey::Path => {
                let mut keyed: Vec<(String, (u16, u32))> = hits.par_iter().map(|&h| (guards[h.0 as usize].parent_path(h.1).to_lowercase(), h)).collect();
                keyed.par_sort_by(|a, b| a.0.cmp(&b.0).then_with(|| guards[a.1 .0 as usize].lower_bytes_safe(a.1 .1).cmp(guards[b.1 .0 as usize].lower_bytes_safe(b.1 .1))));
                for (o, k) in hits.iter_mut().zip(keyed) { *o = k.1; }
            }
        }
        if desc { hits.reverse(); }
    }

    pub fn rows(&self, start: usize, count: usize) -> Vec<Row> {
        let res = self.results.lock().unwrap();
        let ds = self.drives.read().unwrap();
        res.iter().skip(start).take(count).filter_map(|&(s, i)| {
            let d = ds.get(s as usize)?;
            let idx = d.index.read().unwrap();
            let e = idx.entries.get(i as usize)?;
            Some(Row { name: idx.name(i).to_string(), path: idx.parent_path(i), drive: d.info.id.clone(), fs: d.info.fs.clone(),
                size: if e.is_dir() { -1 } else { e.size as i64 }, mtime: e.mtime, is_dir: e.is_dir() })
        }).collect()
    }

    pub fn full_path_of(&self, row: usize) -> Option<String> {
        let res = self.results.lock().unwrap();
        let &(s, i) = res.get(row)?;
        let ds = self.drives.read().unwrap();
        let idx = ds.get(s as usize)?.index.read().unwrap();
        if (i as usize) < idx.entries.len() && !idx.entries[i as usize].is_deleted() { Some(idx.full_path(i)) } else { None }
    }

    pub fn wait_idle(&self, timeout: Duration) -> bool {
        let t = Instant::now();
        while t.elapsed() < timeout {
            if self.drives.read().unwrap().iter().all(|d| !d.scanning.load(Ordering::Relaxed)) { return true; }
            std::thread::sleep(Duration::from_millis(20));
        }
        false
    }
}

impl DriveIndex {
    pub fn lower_bytes_safe(&self, i: u32) -> &[u8] { if (i as usize) < self.entries.len() { self.lower_bytes(i) } else { b"" } }
}
