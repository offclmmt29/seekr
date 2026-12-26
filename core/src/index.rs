//! Compact in-memory index of one drive. Names live in two big byte arenas
//! (original and lower-cased) so a search is a memory scan, not a pointer chase.
use bytemuck::{Pod, Zeroable};
use std::collections::HashMap;

pub const NONE: u32 = u32::MAX;
pub const DIR: u8 = 1;
pub const DELETED: u8 = 2;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable, Debug)]
pub struct Entry {
    pub name_off: u32,
    pub lower_off: u32,
    pub parent: u32,
    pub name_len: u16,
    pub lower_len: u16,
    pub size: u64,
    pub mtime: i64, // ms since Unix epoch
    pub flags: u8,
    pub _pad: [u8; 7],
}

impl Entry {
    pub fn is_dir(&self) -> bool { self.flags & DIR != 0 }
    pub fn is_deleted(&self) -> bool { self.flags & DELETED != 0 }
}

/// A child as read from disk, before it gets an id.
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
    pub lower: Vec<u8>,
    pub entries: Vec<Entry>,
    /// hash(parent, lowercase name) -> dir id. Directories only. Rebuilt after load.
    pub dir_map: HashMap<u64, u32>,
    pub deleted: usize,
}

pub fn lower_name(s: &str) -> String {
    if s.is_ascii() { s.to_ascii_lowercase() } else { s.to_lowercase() }
}

fn dir_key(parent: u32, lower: &[u8]) -> u64 {
    // FNV-1a
    let mut h: u64 = 0xcbf29ce484222325 ^ parent as u64;
    for &b in lower { h ^= b as u64; h = h.wrapping_mul(0x100000001b3); }
    h
}

impl DriveIndex {
    pub fn new(root: &str) -> Self {
        let mut i = DriveIndex::default();
        i.push(NONE, &Child { name: root.to_string(), is_dir: true, size: 0, mtime: 0 });
        i
    }

    pub fn len(&self) -> usize { self.entries.len() - self.deleted }

    pub fn push(&mut self, parent: u32, c: &Child) -> u32 {
        let id = self.entries.len() as u32;
        let name = if c.name.len() > u16::MAX as usize { &c.name[..c.name.floor_char_boundary(u16::MAX as usize)] } else { &c.name[..] };
        let low = lower_name(name);
        let low = if low.len() > u16::MAX as usize { low[..low.floor_char_boundary(u16::MAX as usize)].to_string() } else { low };
        let e = Entry {
            name_off: self.names.len() as u32,
            lower_off: self.lower.len() as u32,
            parent,
            name_len: name.len() as u16,
            lower_len: low.len() as u16,
            size: c.size,
            mtime: c.mtime,
            flags: if c.is_dir { DIR } else { 0 },
            _pad: [0; 7],
        };
        self.names.extend_from_slice(name.as_bytes());
        self.names.push(0);
        self.lower.extend_from_slice(low.as_bytes());
        self.lower.push(0);
        self.entries.push(e);
        if c.is_dir && parent != NONE { self.dir_map.insert(dir_key(parent, low.as_bytes()), id); }
        id
    }

    pub fn name(&self, i: u32) -> &str {
        let e = &self.entries[i as usize];
        std::str::from_utf8(&self.names[e.name_off as usize..e.name_off as usize + e.name_len as usize]).unwrap_or("?")
    }
    pub fn name_bytes(&self, i: u32) -> &[u8] {
        let e = &self.entries[i as usize];
        &self.names[e.name_off as usize..e.name_off as usize + e.name_len as usize]
    }
    pub fn lower_bytes(&self, i: u32) -> &[u8] {
        let e = &self.entries[i as usize];
        &self.lower[e.lower_off as usize..e.lower_off as usize + e.lower_len as usize]
    }

    pub fn full_path(&self, mut i: u32) -> String {
        let mut parts: Vec<&str> = Vec::with_capacity(8);
        loop {
            parts.push(self.name(i));
            let p = self.entries[i as usize].parent;
            if p == NONE { break; }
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

    /// Path of the folder that contains entry `i` (the "Path" column).
    pub fn parent_path(&self, i: u32) -> String {
        let p = self.entries[i as usize].parent;
        if p == NONE { String::new() } else { self.full_path(p) }
    }

    pub fn rebuild_dir_map(&mut self) {
        self.dir_map.clear();
        for (i, e) in self.entries.iter().enumerate() {
            if e.is_dir() && !e.is_deleted() && e.parent != NONE {
                let l = &self.lower[e.lower_off as usize..e.lower_off as usize + e.lower_len as usize];
                self.dir_map.insert(dir_key(e.parent, l), i as u32);
            }
        }
    }

    /// Find a directory by its path components below the root.
    pub fn find_dir(&self, comps: &[String]) -> Option<u32> {
        let mut cur = 0u32;
        for c in comps {
            let l = lower_name(c);
            let id = *self.dir_map.get(&dir_key(cur, l.as_bytes()))?;
            let e = &self.entries[id as usize];
            if e.is_deleted() || e.parent != cur || self.lower_bytes(id) != l.as_bytes() { return None; }
            cur = id;
        }
        Some(cur)
    }

    /// parent -> children adjacency (CSR), skipping deleted entries.
    pub fn adjacency(&self) -> (Vec<u32>, Vec<u32>) {
        let n = self.entries.len();
        let mut start = vec![0u32; n + 1];
        for e in &self.entries { if !e.is_deleted() && e.parent != NONE { start[e.parent as usize + 1] += 1; } }
        for i in 0..n { start[i + 1] += start[i]; }
        let mut fill = start.clone();
        let mut list = vec![0u32; start[n] as usize];
        for (i, e) in self.entries.iter().enumerate() {
            if !e.is_deleted() && e.parent != NONE {
                list[fill[e.parent as usize] as usize] = i as u32;
                fill[e.parent as usize] += 1;
            }
        }
        (start, list)
    }

    /// Mark everything below a deleted directory as deleted (parents always precede children).
    pub fn propagate_deleted(&mut self) {
        for i in 1..self.entries.len() {
            let p = self.entries[i].parent;
            if p != NONE && self.entries[p as usize].is_deleted() && !self.entries[i].is_deleted() {
                self.entries[i].flags |= DELETED;
                self.deleted += 1;
            }
        }
    }

    pub fn mark_deleted(&mut self, id: u32) {
        let e = &mut self.entries[id as usize];
        if !e.is_deleted() { e.flags |= DELETED; self.deleted += 1; }
    }

    /// Drop deleted entries and renumber. Returns a fresh index.
    pub fn compacted(&self) -> DriveIndex {
        let mut map = vec![NONE; self.entries.len()];
        let mut out = DriveIndex::default();
        for (i, e) in self.entries.iter().enumerate() {
            if e.is_deleted() { continue; }
            let parent = if e.parent == NONE { NONE } else { map[e.parent as usize] };
            let c = Child { name: self.name(i as u32).to_string(), is_dir: e.is_dir(), size: e.size, mtime: e.mtime };
            map[i] = out.push(parent, &c);
        }
        out
    }
}
