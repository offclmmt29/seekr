//! Finding the connected disks: fixed drives (HDD, SSD) and removable drives.
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq)]
pub struct DriveInfo {
    /// Stable identity, used for the saved index and the on/off setting. It stays the same
    /// if Windows gives the drive another letter.
    pub key: String,
    /// What the Drive column shows, e.g. `C:`.
    pub id: String,
    pub root: PathBuf,
    pub fs: String,
    pub removable: bool,
    pub label: String,
    pub total_bytes: u64,
}

/// The drives that are connected and ready right now.
#[cfg(windows)]
pub fn detect() -> Vec<DriveInfo> {
    use windows_sys::Win32::Storage::FileSystem::{GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW};
    const DRIVE_REMOVABLE: u32 = 2;
    const DRIVE_FIXED: u32 = 3;
    fn wide(s: &str) -> Vec<u16> { s.encode_utf16().chain(Some(0)).collect() }
    fn text(b: &[u16]) -> String { String::from_utf16_lossy(&b[..b.iter().position(|&c| c == 0).unwrap_or(b.len())]) }

    let mask = unsafe { GetLogicalDrives() };
    let mut out = Vec::new();
    for i in 0..26u32 {
        if mask & (1 << i) == 0 { continue; }
        let letter = (b'A' + i as u8) as char;
        let root = format!("{letter}:\\");
        let w = wide(&root);
        let kind = unsafe { GetDriveTypeW(w.as_ptr()) };
        if kind != DRIVE_FIXED && kind != DRIVE_REMOVABLE { continue; }
        let (mut label, mut fs_name) = ([0u16; 261], [0u16; 64]);
        let mut serial = 0u32;
        let ready = unsafe {
            GetVolumeInformationW(w.as_ptr(), label.as_mut_ptr(), 261, &mut serial, std::ptr::null_mut(), std::ptr::null_mut(), fs_name.as_mut_ptr(), 64)
        };
        if ready == 0 { continue; } // no disk in the reader, or locked
        let mut total = 0u64;
        unsafe { GetDiskFreeSpaceExW(w.as_ptr(), std::ptr::null_mut(), &mut total, std::ptr::null_mut()) };
        out.push(DriveInfo {
            // a volume with no serial number falls back to its letter
            key: if serial != 0 { format!("vol-{serial:08x}") } else { format!("vol-none-{letter}") },
            id: format!("{letter}:"),
            root: PathBuf::from(root),
            fs: text(&fs_name),
            removable: kind == DRIVE_REMOVABLE,
            label: text(&label),
            total_bytes: total,
        });
    }
    out
}

/// Seekr is a Windows program; elsewhere there is nothing to detect.
#[cfg(not(windows))]
pub fn detect() -> Vec<DriveInfo> { Vec::new() }
