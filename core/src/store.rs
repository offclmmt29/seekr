//! Saved index: one binary file per volume, written atomically.
use crate::index::*;
use std::io::{self, Read, Write};
use std::path::Path;

const MAGIC: &[u8; 8] = b"SEEKR001";

pub fn save(idx: &DriveIndex, path: &Path) -> io::Result<()> {
    let compact;
    let idx = if idx.deleted > 0 { compact = idx.compacted(); &compact } else { idx };
    let tmp = path.with_extension("tmp");
    {
        let mut f = io::BufWriter::with_capacity(1 << 20, std::fs::File::create(&tmp)?);
        f.write_all(MAGIC)?;
        for n in [idx.entries.len(), idx.names.len(), idx.lower.len()] { f.write_all(&(n as u64).to_le_bytes())?; }
        f.write_all(bytemuck::cast_slice(&idx.entries))?;
        f.write_all(&idx.names)?;
        f.write_all(&idx.lower)?;
        f.flush()?;
    }
    std::fs::rename(tmp, path)
}

fn bad(m: &str) -> io::Error { io::Error::new(io::ErrorKind::InvalidData, m.to_string()) }

pub fn load(path: &Path) -> io::Result<DriveIndex> {
    let mut f = io::BufReader::with_capacity(1 << 20, std::fs::File::open(path)?);
    let mut m = [0u8; 8];
    f.read_exact(&mut m)?;
    if &m != MAGIC { return Err(bad("not a Seekr index")); }
    let mut n = [0usize; 3];
    for v in n.iter_mut() { let mut b = [0u8; 8]; f.read_exact(&mut b)?; *v = u64::from_le_bytes(b) as usize; }
    let (ne, nn, nl) = (n[0], n[1], n[2]);
    if ne == 0 || ne > u32::MAX as usize || nn > u32::MAX as usize || nl > u32::MAX as usize { return Err(bad("bad sizes")); }
    let mut entries = vec![Entry::zeroed_entry(); ne];
    f.read_exact(bytemuck::cast_slice_mut(&mut entries))?;
    let mut names = vec![0u8; nn];
    f.read_exact(&mut names)?;
    let mut lower = vec![0u8; nl];
    f.read_exact(&mut lower)?;
    // validate so a damaged file can never cause an out-of-range read later
    for (i, e) in entries.iter().enumerate() {
        if e.name_off as usize + e.name_len as usize > nn || e.lower_off as usize + e.lower_len as usize > nl { return Err(bad("bad offsets")); }
        if (i == 0) != (e.parent == NONE) || (e.parent != NONE && e.parent as usize >= i) { return Err(bad("bad parent")); }
        if std::str::from_utf8(&names[e.name_off as usize..(e.name_off + e.name_len as u32) as usize]).is_err() { return Err(bad("bad name")); }
    }
    let mut idx = DriveIndex { names, lower, entries, ..Default::default() };
    idx.rebuild_dir_map();
    Ok(idx)
}

impl Entry {
    pub fn zeroed_entry() -> Entry { bytemuck::Zeroable::zeroed() }
}
