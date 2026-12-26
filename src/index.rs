//! The in-memory index of one drive.
//!
//! Every file and folder is one fixed-size `Entry`. All names live in two big byte arenas
//! (as written, and case-folded) so that a search is a straight memory scan.
use bytemuck::{Pod, Zeroable};
use std::collections::HashMap;

pub const NO_PARENT: u32 = u32::MAX;
pub const F_DIR: u8 = 1;
pub const F_GONE: u8 = 2;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable, Debug)]
pub struct Entry {
    pub name_off: u32,
    pub fold_off: u32,
    pub parent: u32,
    pub name_len: u16,
    pub fold_len: u16,
    pub size: u64,
    pub mtime: i64, // milliseconds since 1970
    pub flags: u8,
    pub pad: [u8; 7],
}

impl Entry {
    pub fn is_dir(&self) -> bool { self.flags & F_DIR != 0 }
    pub fn is_gone(&self) -> bool { self.flags & F_GONE != 0 }
}

/// One item as read from disk, before it gets a place in the index.
#[derive(Clone, Debug)]
pub struct Child {
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
    pub mtime: i64,
}

#[derive(Default)]
pub struct DriveIndex {
    pub names: Vec<u8>,
    pub folded: Vec<u8>,
    pub entries: Vec<Entry>,
    /// (parent id, folded name) hash -> folder id. Folders only; rebuilt after a load.
    pub dirs: HashMap<u64, u32>,
    pub gone: usize,
}

pub fn fold(s: &str) -> String {
    if s.is_ascii() { s.to_ascii_lowercase() } else { s.to_lowercase() }
}

fn dir_key(parent: u32, folded: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325 ^ u64::from(parent);
    for &b in folded {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

fn cut(s: &str, max: usize) -> &str {
    if s.len() <= max { return s; }
    let mut n = max;
    while !s.is_char_boundary(n) { n -= 1; }
    &s[..n]
}

impl DriveIndex {
    /// A new index holding only the root folder (entry 0), named like the drive root, e.g. `E:\`.
    pub fn new(root: &str) -> Self {
        let mut i = DriveIndex::default();
        i.push(NO_PARENT, &Child { name: root.to_string(), is_dir: true, size: 0, mtime: 0 });
        i
    }

    /// Number of live entries, not counting the root.
    pub fn len(&self) -> usize { self.entries.len() - self.gone - 1 }

    pub fn push(&mut self, parent: u32, c: &Child) -> u32 {
        let id = self.entries.len() as u32;
        let name = cut(&c.name, u16::MAX as usize);
        let f = fold(name);
        let f = cut(&f, u16::MAX as usize);
        self.entries.push(Entry {
            name_off: self.names.len() as u32,
            fold_off: self.folded.len() as u32,
            parent,
            name_len: name.len() as u16,
            fold_len: f.len() as u16,
            size: c.size,
            mtime: c.mtime,
            flags: if c.is_dir { F_DIR } else { 0 },
            pad: [0; 7],
        });
        self.names.extend_from_slice(name.as_bytes());
        self.names.push(0);
        self.folded.extend_from_slice(f.as_bytes());
        self.folded.push(0);
        if c.is_dir && parent != NO_PARENT { self.dirs.insert(dir_key(parent, f.as_bytes()), id); }
        id
    }

    pub fn name_bytes(&self, i: u32) -> &[u8] {
        let e = &self.entries[i as usize];
        &self.names[e.name_off as usize..e.name_off as usize + e.name_len as usize]
    }
    pub fn folded_bytes(&self, i: u32) -> &[u8] {
        let e = &self.entries[i as usize];
        &self.folded[e.fold_off as usize..e.fold_off as usize + e.fold_len as usize]
    }
    pub fn name(&self, i: u32) -> &str { std::str::from_utf8(self.name_bytes(i)).unwrap_or("?") }

    /// Same as `folded_bytes` but returns nothing for an id that is out of range.
    pub fn folded_or_empty(&self, i: u32) -> &[u8] {
        if (i as usize) < self.entries.len() { self.folded_bytes(i) } else { b"" }
    }

    pub fn full_path(&self, mut i: u32) -> String {
        let mut parts: Vec<&str> = Vec::with_capacity(8);
        loop {
            parts.push(self.name(i));
            let p = self.entries[i as usize].parent;
            if p == NO_PARENT { break; }
            i = p;
        }
        let sep = std::path::MAIN_SEPARATOR;
        let mut out = String::new();
        for (k, p) in parts.iter().rev().enumerate() {
            if k > 0 && !out.ends_with(sep) { out.push(sep); }
            out.push_str(p);
        }
        out
    }

    /// The folder that holds entry `i` (the "Path" column).
    pub fn folder_of(&self, i: u32) -> String {
        match self.entries[i as usize].parent { NO_PARENT => String::new(), p => self.full_path(p) }
    }

    pub fn rebuild_dirs(&mut self) {
        self.dirs.clear();
        for i in 1..self.entries.len() {
            let e = self.entries[i];
            if e.is_dir() && !e.is_gone() {
                let f = &self.folded[e.fold_off as usize..e.fold_off as usize + e.fold_len as usize];
                let k = dir_key(e.parent, f);
                self.dirs.insert(k, i as u32);
            }
        }
    }

    /// Find a folder from its path components below the root.
    pub fn find_dir(&self, comps: &[String]) -> Option<u32> {
        let mut cur = 0u32;
        for c in comps {
            let f = fold(c);
            let id = *self.dirs.get(&dir_key(cur, f.as_bytes()))?;
            let e = &self.entries[id as usize];
            if e.is_gone() || e.parent != cur || self.folded_bytes(id) != f.as_bytes() { return None; }
            cur = id;
        }
        Some(cur)
    }

    /// parent -> children lists in compressed form: children of `p` are `list[start[p]..start[p+1]]`.
    pub fn children_table(&self) -> (Vec<u32>, Vec<u32>) {
        let n = self.entries.len();
        let mut start = vec![0u32; n + 1];
        for e in &self.entries {
            if !e.is_gone() && e.parent != NO_PARENT { start[e.parent as usize + 1] += 1; }
        }
        for i in 0..n { start[i + 1] += start[i]; }
        let mut next = start.clone();
        let mut list = vec![0u32; start[n] as usize];
        for (i, e) in self.entries.iter().enumerate() {
            if !e.is_gone() && e.parent != NO_PARENT {
                list[next[e.parent as usize] as usize] = i as u32;
                next[e.parent as usize] += 1;
            }
        }
        (start, list)
    }

    pub fn mark_gone(&mut self, id: u32) {
        let e = &mut self.entries[id as usize];
        if !e.is_gone() { e.flags |= F_GONE; self.gone += 1; }
    }

    /// Everything below a removed folder is removed too (parents always come before children).
    pub fn spread_gone(&mut self) {
        for i in 1..self.entries.len() {
            let p = self.entries[i].parent as usize;
            if self.entries[p].is_gone() && !self.entries[i].is_gone() {
                self.entries[i].flags |= F_GONE;
                self.gone += 1;
            }
        }
    }

    /// A copy without the removed entries, renumbered.
    pub fn compacted(&self) -> DriveIndex {
        let mut map = vec![NO_PARENT; self.entries.len()];
        let mut out = DriveIndex::default();
        for (i, e) in self.entries.iter().enumerate() {
            if e.is_gone() { continue; }
            let parent = if e.parent == NO_PARENT { NO_PARENT } else { map[e.parent as usize] };
            let c = Child { name: self.name(i as u32).to_string(), is_dir: e.is_dir(), size: e.size, mtime: e.mtime };
            map[i] = out.push(parent, &c);
        }
        out
    }
}
