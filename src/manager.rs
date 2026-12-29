//! The brain: finds drives, indexes them, keeps the indexes saved and live, and answers searches.
use crate::drives::{self, DriveInfo};
use crate::index::*;
use crate::query::{Opts, Query};
use crate::{live, scan, store};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Bookmark {
    pub name: String,
    pub query: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Settings {
    pub auto_include: bool,
    /// Drives the user switched off, by drive key.
    pub disabled: Vec<String>,
    pub bookmarks: Vec<Bookmark>,
    /// The HTTP search page. Off unless this is set to true in settings.json.
    pub http_enabled: bool,
    pub http_port: u16,
    /// Show Seekr with a key combination that works from anywhere.
    pub hotkey_enabled: bool,
    pub hotkey: String,
    /// Folders Seekr leaves out of the index, with everything inside them.
    pub excluded: Vec<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { auto_include: true, disabled: vec![], bookmarks: vec![], http_enabled: false, http_port: 8080, hotkey_enabled: true, hotkey: "Ctrl+Alt+S".into(), excluded: vec![] }
    }
}

pub struct DriveState {
    pub uid: u32,
    pub info: DriveInfo,
    pub index: RwLock<DriveIndex>,
    pub connected: AtomicBool,
    pub scanning: AtomicBool,
    /// Entries found so far by the running scan.
    pub progress: AtomicU64,
    /// Size of the saved index being re-checked (0 = unknown); used for the percentage.
    pub estimate: AtomicU64,
    /// The folder the running scan is in.
    pub current: Mutex<String>,
    /// Counts changes the live watcher applied, so windows know when to refresh their results.
    pub rev: AtomicU64,
    pub unsaved: AtomicBool,
    pub cancel: AtomicBool,
    pub watcher: Mutex<Option<notify::RecommendedWatcher>>,
    pub watching: AtomicBool,
    /// Copy of the excluded folders from the settings, for the scanner and the watcher.
    pub excluded: RwLock<Vec<String>>,
}

#[derive(Serialize, Clone, Debug)]
pub struct DriveStatus {
    pub key: String,
    pub id: String,
    pub label: String,
    pub fs: String,
    pub removable: bool,
    pub total_bytes: u64,
    pub files: u64,
    pub enabled: bool,
    pub connected: bool,
    /// "up_to_date", "indexing", "disconnected" or "off"
    pub state: String,
    pub percent: Option<u32>,
    pub method: String,
    /// The folder being scanned (while indexing)
    pub current: String,
    pub rev: u64,
}

#[derive(Serialize, Clone, Debug)]
pub struct Row {
    pub name: String,
    pub path: String,
    pub drive: String,
    pub fs: String,
    pub size: i64,
    pub mtime: i64,
    pub is_dir: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SortKey { Name, Type, Path, Drive, Size, Date }

/// What the filter bar asks for. Every part is optional.
#[derive(Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Filter {
    /// "all", "media", "docs" or "folders"
    pub cat: String,
    pub min_size: Option<i64>,
    pub max_size: Option<i64>,
    /// Earliest modified time, milliseconds since 1970
    pub min_mtime: Option<i64>,
}

impl Filter {
    fn is_empty(&self) -> bool {
        matches!(self.cat.as_str(), "" | "all") && self.min_size.is_none() && self.max_size.is_none() && self.min_mtime.is_none()
    }

    fn keeps(&self, idx: &DriveIndex, i: u32) -> bool {
        let Some(e) = idx.entries.get(i as usize) else { return false };
        match self.cat.as_str() {
            "folders" => if !e.is_dir() { return false },
            "media" => if e.is_dir() || !is_media(ext_of(idx.folded_or_empty(i))) { return false },
            "docs" => if e.is_dir() || !is_document(ext_of(idx.folded_or_empty(i))) { return false },
            _ => {}
        }
        if self.min_size.is_some() || self.max_size.is_some() {
            if e.is_dir() { return false; }
            let s = e.size as i64;
            if self.min_size.map_or(false, |m| s < m) || self.max_size.map_or(false, |m| s > m) { return false; }
        }
        self.min_mtime.map_or(true, |m| e.mtime >= m)
    }
}

/// The result list of one window. `epoch` says which version of the indexes it belongs to.
struct Results {
    epoch: u64,
    hits: Vec<(u32, u32)>, // (drive uid, entry id)
}

pub struct Seekr {
    pub data_dir: PathBuf,
    pub drives: RwLock<Vec<Arc<DriveState>>>,
    pub settings: RwLock<Settings>,
    /// One result list per window, so windows never see each other's results.
    results: Mutex<HashMap<String, Results>>,
    /// Bumped whenever an index is replaced; older result lists then stop resolving.
    epoch: AtomicU64,
    next_uid: AtomicU32,
    stop: AtomicBool,
}

impl Seekr {
    pub fn new(data_dir: PathBuf) -> Arc<Seekr> {
        let _ = std::fs::create_dir_all(&data_dir);
        let settings = std::fs::read(data_dir.join("settings.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        Arc::new(Seekr {
            data_dir,
            drives: RwLock::new(vec![]),
            settings: RwLock::new(settings),
            results: Mutex::new(HashMap::new()),
            epoch: AtomicU64::new(0),
            next_uid: AtomicU32::new(1),
            stop: AtomicBool::new(false),
        })
    }

    pub fn save_settings(&self) {
        if let Ok(b) = serde_json::to_vec_pretty(&*self.settings.read().unwrap()) {
            let _ = std::fs::write(self.data_dir.join("settings.json"), b);
        }
    }

    fn index_file(&self, key: &str) -> PathBuf {
        let safe: String = key.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' }).collect();
        self.data_dir.join(format!("index-{safe}.bin"))
    }

    /// Look for plugged-in and removed drives every two seconds, and save changed indexes every minute.
    pub fn start(self: &Arc<Self>) {
        let me = self.clone();
        std::thread::spawn(move || {
            let mut saved_at = Instant::now();
            while !me.stop.load(Ordering::Relaxed) {
                me.refresh_drives();
                if saved_at.elapsed() > Duration::from_secs(60) {
                    me.save_unsaved();
                    saved_at = Instant::now();
                }
                std::thread::sleep(Duration::from_secs(2));
            }
        });
    }

    pub fn shutdown(&self) {
        self.stop.store(true, Ordering::Relaxed);
        self.save_unsaved();
        self.save_settings();
    }

    pub fn save_unsaved(&self) {
        for d in self.drives.read().unwrap().iter() {
            if d.unsaved.swap(false, Ordering::Relaxed) && !d.scanning.load(Ordering::Relaxed) {
                let _ = store::save(&d.index.read().unwrap(), &self.index_file(&d.info.key));
            }
        }
    }

    pub fn refresh_drives(self: &Arc<Self>) { self.sync_drives(drives::detect()); }

    /// Bring the known drives in line with the list of drives that are connected now.
    pub fn sync_drives(self: &Arc<Self>, found: Vec<DriveInfo>) {
        let (auto, disabled) = {
            let s = self.settings.read().unwrap();
            (s.auto_include, s.disabled.clone())
        };
        let known: Vec<Arc<DriveState>> = self.drives.read().unwrap().clone();

        for d in &known {
            if d.connected.load(Ordering::Relaxed) && !found.iter().any(|f| f.key == d.info.key && f.root == d.info.root) {
                self.disconnect(d);
            }
        }
        for f in found {
            let off = disabled.contains(&f.key);
            match known.iter().find(|d| d.info.key == f.key && d.info.root == f.root).cloned() {
                Some(d) => {
                    let on = d.connected.load(Ordering::Relaxed);
                    if !on && !off { self.connect(&d); }
                    if on && off { self.disconnect(&d); }
                }
                None => {
                    // a drive that came back under another letter: forget the old entry (its saved index is reused)
                    self.drives.write().unwrap().retain(|d| d.info.key != f.key);
                    let d = Arc::new(DriveState {
                        uid: self.next_uid.fetch_add(1, Ordering::Relaxed),
                        index: RwLock::new(DriveIndex::new(&f.root.to_string_lossy())),
                        info: f,
                        connected: AtomicBool::new(false),
                        scanning: AtomicBool::new(false),
                        progress: AtomicU64::new(0),
                        current: Mutex::new(String::new()),
                        rev: AtomicU64::new(0),
                        estimate: AtomicU64::new(0),
                        unsaved: AtomicBool::new(false),
                        cancel: AtomicBool::new(false),
                        watcher: Mutex::new(None),
                        watching: AtomicBool::new(false),
                        excluded: RwLock::new(self.settings.read().unwrap().excluded.clone()),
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
        d.watching.store(false, Ordering::Relaxed);
        if !d.scanning.load(Ordering::Relaxed) && d.unsaved.swap(false, Ordering::Relaxed) {
            let _ = store::save(&d.index.read().unwrap(), &self.index_file(&d.info.key));
        }
    }

    fn connect(self: &Arc<Self>, d: &Arc<DriveState>) {
        if d.scanning.swap(true, Ordering::SeqCst) { return; } // an earlier scan is still winding down; next poll retries
        d.connected.store(true, Ordering::Relaxed);
        d.cancel.store(false, Ordering::Relaxed);
        let (me, d) = (self.clone(), d.clone());
        std::thread::spawn(move || me.index_drive(&d));
    }

    /// Load the saved index (searchable at once), then re-check it, or scan from scratch.
    fn index_drive(self: &Arc<Self>, d: &Arc<DriveState>) {
        let file = self.index_file(&d.info.key);
        let root = d.info.root.to_string_lossy().into_owned();
        if let Ok(saved) = store::load(&file) {
            if saved.name_bytes(0) == root.as_bytes() {
                d.estimate.store(saved.len() as u64, Ordering::Relaxed);
                *d.index.write().unwrap() = saved;
                self.epoch.fetch_add(1, Ordering::Relaxed);
            }
        }
        d.progress.store(0, Ordering::Relaxed);
        let has_prior = d.index.read().unwrap().entries.len() > 1;
        let finished = if has_prior {
            let mut target = scan::Target::Own(DriveIndex::new(&root));
            {
                let prior = d.index.read().unwrap();
                let ex = d.excluded.read().unwrap().clone();
                scan::scan_excluding(&d.info.root, &mut target, Some(&prior), &d.progress, &d.current, &d.cancel, &ex);
            }
            if d.cancel.load(Ordering::Relaxed) {
                false
            } else {
                if let scan::Target::Own(fresh) = target {
                    *d.index.write().unwrap() = fresh;
                    self.epoch.fetch_add(1, Ordering::Relaxed);
                }
                true
            }
        } else {
            *d.index.write().unwrap() = DriveIndex::new(&root);
            self.epoch.fetch_add(1, Ordering::Relaxed);
            let mut target = scan::Target::Live(&d.index);
            let ex = d.excluded.read().unwrap().clone();
            scan::scan_excluding(&d.info.root, &mut target, None, &d.progress, &d.current, &d.cancel, &ex);
            !d.cancel.load(Ordering::Relaxed)
        };
        if finished {
            let _ = store::save(&d.index.read().unwrap(), &file);
            d.estimate.store(0, Ordering::Relaxed);
            d.scanning.store(false, Ordering::SeqCst);
            if d.connected.load(Ordering::Relaxed) {
                let w = live::watch(d.clone());
                d.watching.store(w.is_some(), Ordering::Relaxed);
                *d.watcher.lock().unwrap() = w;
            }
        } else {
            d.scanning.store(false, Ordering::SeqCst);
        }
    }

    pub fn set_drive_enabled(self: &Arc<Self>, key: &str, on: bool) {
        {
            let mut s = self.settings.write().unwrap();
            s.disabled.retain(|k| k != key);
            if !on { s.disabled.push(key.to_string()); }
        }
        self.save_settings();
        self.refresh_drives();
    }

    pub fn set_auto_include(self: &Arc<Self>, on: bool) {
        self.settings.write().unwrap().auto_include = on;
        self.save_settings();
        self.refresh_drives();
    }

    /// Replace the list of excluded folders, then rebuild the indexes so the change shows in the results.
    pub fn set_excluded(self: &Arc<Self>, list: Vec<String>) {
        let mut clean: Vec<String> = Vec::new();
        for f in list {
            let f = f.trim().to_string();
            if !f.is_empty() && !clean.iter().any(|x| x.eq_ignore_ascii_case(&f)) { clean.push(f); }
        }
        if clean == self.settings.read().unwrap().excluded { return; }
        self.settings.write().unwrap().excluded = clean.clone();
        self.save_settings();
        for d in self.drives.read().unwrap().iter() { *d.excluded.write().unwrap() = clean.clone(); }
        self.rebuild();
    }

    /// Throw away the saved indexes and scan everything again.
    pub fn rebuild(self: &Arc<Self>) {
        let old: Vec<Arc<DriveState>> = std::mem::take(&mut *self.drives.write().unwrap());
        for d in &old {
            self.disconnect(d);
            let _ = std::fs::remove_file(self.index_file(&d.info.key));
        }
        self.epoch.fetch_add(1, Ordering::Relaxed);
        self.refresh_drives();
    }

    pub fn statuses(&self) -> Vec<DriveStatus> {
        let disabled = self.settings.read().unwrap().disabled.clone();
        self.drives.read().unwrap().iter().map(|d| {
            let connected = d.connected.load(Ordering::Relaxed);
            let scanning = d.scanning.load(Ordering::Relaxed);
            let enabled = !disabled.contains(&d.info.key);
            let est = d.estimate.load(Ordering::Relaxed);
            let percent = if scanning && est > 0 { Some((d.progress.load(Ordering::Relaxed) * 100 / est).min(99) as u32) } else { None };
            let state = if !enabled { "off" } else if !connected { "disconnected" } else if scanning { "indexing" } else { "up_to_date" };
            let method = if d.watching.load(Ordering::Relaxed) || scanning { "Saved index + folder watch" } else { "Saved index" };
            DriveStatus {
                key: d.info.key.clone(), id: d.info.id.clone(), label: d.info.label.clone(), fs: d.info.fs.clone(),
                removable: d.info.removable, total_bytes: d.info.total_bytes, files: d.index.read().unwrap().len() as u64,
                enabled, connected, state: state.into(), percent, method: method.into(),
                current: if scanning { d.current.lock().unwrap().clone() } else { String::new() },
                rev: d.rev.load(Ordering::Relaxed),
            }
        }).collect()
    }

    /// Search every connected drive for `owner` (a window) and remember the result list. Returns the count.
    pub fn search(&self, owner: &str, text: &str, opts: Opts, key: SortKey, descending: bool) -> Result<usize, String> {
        self.search_filtered(owner, text, opts, key, descending, &Filter::default())
    }

    pub fn search_filtered(&self, owner: &str, text: &str, opts: Opts, key: SortKey, descending: bool, filter: &Filter) -> Result<usize, String> {
        let q = Query::parse(text, opts)?;
        let epoch = self.epoch.load(Ordering::Relaxed);
        let drives: Vec<Arc<DriveState>> = self.drives.read().unwrap().iter().filter(|d| d.connected.load(Ordering::Relaxed)).cloned().collect();
        let mut hits: Vec<(u32, u32)> = Vec::new();
        for d in &drives {
            let idx = d.index.read().unwrap();
            let keep = |i: &u32| filter.is_empty() || filter.keeps(&idx, *i);
            if q.is_empty() {
                hits.extend((1..idx.entries.len() as u32).filter(|&i| !idx.entries[i as usize].is_gone()).filter(keep).map(|i| (d.uid, i)));
            } else {
                hits.extend(q.run(&idx).into_iter().filter(keep).map(|i| (d.uid, i)));
            }
        }
        sort_hits(&drives, &mut hits, key, descending);
        let n = hits.len();
        self.results.lock().unwrap().insert(owner.to_string(), Results { epoch, hits });
        Ok(n)
    }

    fn drive_by_uid(&self, uid: u32) -> Option<Arc<DriveState>> {
        self.drives.read().unwrap().iter().find(|d| d.uid == uid).cloned()
    }

    /// Rows `start..start+count` of a window's result list.
    pub fn rows(&self, owner: &str, start: usize, count: usize) -> Vec<Row> {
        let wanted: Vec<(u32, u32)> = {
            let all = self.results.lock().unwrap();
            match all.get(owner) {
                Some(r) if r.epoch == self.epoch.load(Ordering::Relaxed) => r.hits.iter().skip(start).take(count).copied().collect(),
                _ => return Vec::new(),
            }
        };
        wanted.into_iter().filter_map(|(uid, i)| {
            let d = self.drive_by_uid(uid)?;
            let idx = d.index.read().unwrap();
            let e = idx.entries.get(i as usize)?;
            Some(Row {
                name: idx.name(i).to_string(), path: idx.folder_of(i), drive: d.info.id.clone(), fs: d.info.fs.clone(),
                size: if e.is_dir() { -1 } else { e.size as i64 }, mtime: e.mtime, is_dir: e.is_dir(),
            })
        }).collect()
    }

    /// Full path of row `row` of a window's result list, if that row still exists.
    pub fn full_path(&self, owner: &str, row: usize) -> Option<String> {
        let (uid, i) = {
            let all = self.results.lock().unwrap();
            let r = all.get(owner)?;
            if r.epoch != self.epoch.load(Ordering::Relaxed) { return None; }
            *r.hits.get(row)?
        };
        let d = self.drive_by_uid(uid)?;
        let idx = d.index.read().unwrap();
        let e = idx.entries.get(i as usize)?;
        if e.is_gone() { None } else { Some(idx.full_path(i)) }
    }

    /// Full paths of up to `cap` rows of a window's result list (used by Select All, then Copy).
    pub fn full_paths(&self, owner: &str, cap: usize) -> Vec<String> {
        let hits: Vec<_> = {
            let all = self.results.lock().unwrap();
            match all.get(owner) {
                Some(r) if r.epoch == self.epoch.load(Ordering::Relaxed) => r.hits.iter().take(cap).copied().collect(),
                _ => return Vec::new(),
            }
        };
        let mut out = Vec::with_capacity(hits.len());
        let mut cur: Option<(u32, Arc<DriveState>)> = None;
        for (uid, i) in hits {
            if cur.as_ref().map_or(true, |(u, _)| *u != uid) {
                cur = self.drive_by_uid(uid).map(|d| (uid, d));
            }
            if let Some((_, d)) = &cur {
                let idx = d.index.read().unwrap();
                if let Some(e) = idx.entries.get(i as usize) {
                    if !e.is_gone() { out.push(idx.full_path(i)); }
                }
            }
        }
        out
    }

    /// After this program changed files itself (rename, delete): bring the index up to date for their folders right away.
    pub fn refresh_after_change(&self, paths: &[PathBuf]) {
        let drives: Vec<Arc<DriveState>> = self.drives.read().unwrap().iter().cloned().collect();
        for d in drives {
            let folders: std::collections::HashSet<PathBuf> = paths.iter().filter_map(|p| p.parent()).filter(|f| f.starts_with(&d.info.root)).map(|f| f.to_path_buf()).collect();
            if !folders.is_empty() { live::apply(&d, folders); }
        }
    }

    /// Full paths of several rows of a window's result list.
    pub fn paths_of(&self, owner: &str, rows: &[usize]) -> Vec<String> { rows.iter().filter_map(|&r| self.full_path(owner, r)).collect() }

    /// A window was closed.
    pub fn forget(&self, owner: &str) { self.results.lock().unwrap().remove(owner); }

    pub fn wait_idle(&self, timeout: Duration) -> bool {
        let t = Instant::now();
        while t.elapsed() < timeout {
            if self.drives.read().unwrap().iter().all(|d| !d.scanning.load(Ordering::Relaxed)) { return true; }
            std::thread::sleep(Duration::from_millis(20));
        }
        false
    }
}

fn sort_hits(drives: &[Arc<DriveState>], hits: &mut [(u32, u32)], key: SortKey, descending: bool) {
    let guards: Vec<_> = drives.iter().map(|d| d.index.read().unwrap()).collect();
    let slot = |uid: u32| drives.iter().position(|d| d.uid == uid).unwrap_or(0);
    match key {
        SortKey::Size => hits.par_sort_unstable_by_key(|&(u, i)| guards[slot(u)].entries.get(i as usize).map_or(0, |e| e.size)),
        SortKey::Date => hits.par_sort_unstable_by_key(|&(u, i)| guards[slot(u)].entries.get(i as usize).map_or(0, |e| e.mtime)),
        SortKey::Drive => hits.par_sort_by(|a, b| {
            drives[slot(a.0)].info.id.cmp(&drives[slot(b.0)].info.id)
                .then_with(|| guards[slot(a.0)].folded_or_empty(a.1).cmp(guards[slot(b.0)].folded_or_empty(b.1)))
        }),
        SortKey::Name => hits.par_sort_unstable_by(|a, b| guards[slot(a.0)].folded_or_empty(a.1).cmp(guards[slot(b.0)].folded_or_empty(b.1))),
        SortKey::Type => {
            // folders have no type and come first; then by extension, then by name
            let mut keyed: Vec<(&[u8], (u32, u32))> = hits.par_iter().map(|&h| {
                let g = &guards[slot(h.0)];
                (if g.entries.get(h.1 as usize).map_or(true, |e| e.is_dir()) { &[][..] } else { ext_of(g.folded_or_empty(h.1)) }, h)
            }).collect();
            keyed.par_sort_by(|a, b| {
                a.0.cmp(b.0).then_with(|| guards[slot(a.1 .0)].folded_or_empty(a.1 .1).cmp(guards[slot(b.1 .0)].folded_or_empty(b.1 .1)))
            });
            for (out, k) in hits.iter_mut().zip(keyed) { *out = k.1; }
        }
        SortKey::Path => {
            let mut keyed: Vec<(String, (u32, u32))> = hits.par_iter().map(|&h| (fold(&guards[slot(h.0)].folder_of(h.1)), h)).collect();
            keyed.par_sort_by(|a, b| {
                a.0.cmp(&b.0).then_with(|| guards[slot(a.1 .0)].folded_or_empty(a.1 .1).cmp(guards[slot(b.1 .0)].folded_or_empty(b.1 .1)))
            });
            for (out, k) in hits.iter_mut().zip(keyed) { *out = k.1; }
        }
    }
    if descending { hits.reverse(); }
    // Media and documents go first, whatever the sort; everything else (system files, folders ...) follows.
    // The order chosen above is kept inside each of the two groups.
    let first: Vec<bool> = hits.par_iter().map(|&(u, i)| {
        let g = &guards[slot(u)];
        g.entries.get(i as usize).map_or(false, |e| !e.is_dir()) && { let x = ext_of(g.folded_or_empty(i)); is_media(x) || is_document(x) }
    }).collect();
    if first.iter().any(|&b| b) && !first.iter().all(|&b| b) {
        let mut out = Vec::with_capacity(hits.len());
        out.extend(hits.iter().zip(&first).filter(|(_, &f)| f).map(|(h, _)| *h));
        out.extend(hits.iter().zip(&first).filter(|(_, &f)| !f).map(|(h, _)| *h));
        hits.copy_from_slice(&out);
    }
}

/// The part of a lower-case name after its last dot ("" when there is none).
pub fn ext_of(name: &[u8]) -> &[u8] {
    match name.iter().rposition(|&b| b == b'.') { Some(i) if i + 1 < name.len() => &name[i + 1..], _ => &[] }
}

/// Pictures, video and audio.
pub fn is_media(ext: &[u8]) -> bool {
    matches!(
        ext,
        b"jpg" | b"jpeg" | b"png" | b"gif" | b"bmp" | b"webp" | b"tif" | b"tiff" | b"heic" | b"heif" | b"svg" | b"psd" | b"raw" | b"cr2" | b"nef" | b"arw" | b"dng"
        | b"mp4" | b"mkv" | b"mov" | b"avi" | b"wmv" | b"flv" | b"webm" | b"m4v" | b"mpg" | b"mpeg" | b"3gp"
        | b"mp3" | b"wav" | b"flac" | b"aac" | b"ogg" | b"m4a" | b"wma" | b"opus" | b"aiff"
    )
}

/// Everyday documents.
pub fn is_document(ext: &[u8]) -> bool {
    matches!(
        ext,
        b"pdf" | b"doc" | b"docx" | b"xls" | b"xlsx" | b"ppt" | b"pptx" | b"odt" | b"ods" | b"odp" | b"txt" | b"rtf" | b"md" | b"csv" | b"epub"
    )
}
