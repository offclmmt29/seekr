//! Saved indexes: one binary file per volume, written to a temporary file and then swapped in.
use crate::index::*;
use std::io::{self, Read, Write};
use std::path::Path;

const MAGIC: &[u8; 8] = b"SEEKRIX2";

pub fn save(idx: &DriveIndex, path: &Path) -> io::Result<()> {
    let compact;
    let idx = if idx.gone > 0 { compact = idx.compacted(); &compact } else { idx };
    let tmp = path.with_extension("tmp");
    {
        let mut f = io::BufWriter::with_capacity(1 << 20, std::fs::File::create(&tmp)?);
        f.write_all(MAGIC)?;
        for n in [idx.entries.len(), idx.names.len(), idx.folded.len()] {
            f.write_all(&(n as u64).to_le_bytes())?;
        }
        f.write_all(bytemuck::cast_slice(&idx.entries))?;
        f.write_all(&idx.names)?;
        f.write_all(&idx.folded)?;
        f.flush()?;
    }
    std::fs::rename(&tmp, path)
}

fn bad(why: &str) -> io::Error { io::Error::new(io::ErrorKind::InvalidData, why.to_string()) }

/// Load a saved index. Everything is checked so that a damaged file is refused, never trusted.
pub fn load(path: &Path) -> io::Result<DriveIndex> {
    let mut f = io::BufReader::with_capacity(1 << 20, std::fs::File::open(path)?);
    let mut magic = [0u8; 8];
    f.read_exact(&mut magic)?;
    if &magic != MAGIC { return Err(bad("not a Seekr index")); }
    let mut counts = [0usize; 3];
    for c in counts.iter_mut() {
        let mut b = [0u8; 8];
        f.read_exact(&mut b)?;
        *c = u64::from_le_bytes(b) as usize;
    }
    let [ne, nn, nf] = counts;
    let limit = u32::MAX as usize;
    if ne == 0 || ne > limit || nn > limit || nf > limit { return Err(bad("bad sizes")); }
    let mut entries: Vec<Entry> = vec![bytemuck::Zeroable::zeroed(); ne];
    f.read_exact(bytemuck::cast_slice_mut(&mut entries))?;
    let mut names = vec![0u8; nn];
    f.read_exact(&mut names)?;
    let mut folded = vec![0u8; nf];
    f.read_exact(&mut folded)?;
    for (i, e) in entries.iter().enumerate() {
        let n_end = e.name_off as usize + e.name_len as usize;
        let f_end = e.fold_off as usize + e.fold_len as usize;
        if n_end > nn || f_end > nf { return Err(bad("bad offsets")); }
        if (i == 0) != (e.parent == NO_PARENT) { return Err(bad("bad root")); }
        if e.parent != NO_PARENT && e.parent as usize >= i { return Err(bad("bad parent")); }
        if std::str::from_utf8(&names[e.name_off as usize..n_end]).is_err() { return Err(bad("bad name")); }
    }
    let mut idx = DriveIndex { names, folded, entries, ..Default::default() };
    idx.rebuild_dirs();
    Ok(idx)
}
