//! Finding connected disks: fixed (HDD/SSD) and removable drives.
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq)]
pub struct DriveInfo {
    /// Stable identity used for the saved index and the on/off setting (survives a changed drive letter on Windows).
    pub key: String,
    /// Short name shown in the Drive column, e.g. "C:" .
    pub id: String,
    pub root: PathBuf,
    pub fs: String,
    pub removable: bool,
    pub label: String,
    pub total_bytes: u64,
}

#[cfg(windows)]
pub fn detect() -> Vec<DriveInfo> {
    use windows_sys::Win32::Storage::FileSystem::*;
    fn wide(s: &str) -> Vec<u16> { s.encode_utf16().chain(Some(0)).collect() }
    fn from(b: &[u16]) -> String { String::from_utf16_lossy(&b[..b.iter().position(|&c| c == 0).unwrap_or(b.len())]) }
    const DRIVE_REMOVABLE: u32 = 2;
    const DRIVE_FIXED: u32 = 3;
    let mask = unsafe { GetLogicalDrives() };
    let mut out = Vec::new();
    for i in 0..26u32 {
        if mask & (1 << i) == 0 { continue; }
        let letter = (b'A' + i as u8) as char;
        let root = format!("{letter}:\\");
        let w = wide(&root);
        let t = unsafe { GetDriveTypeW(w.as_ptr()) };
        if t != DRIVE_FIXED && t != DRIVE_REMOVABLE { continue; }
        let (mut label, mut fsn) = ([0u16; 261], [0u16; 64]);
        let mut serial = 0u32;
        let ok = unsafe { GetVolumeInformationW(w.as_ptr(), label.as_mut_ptr(), 261, &mut serial, std::ptr::null_mut(), std::ptr::null_mut(), fsn.as_mut_ptr(), 64) };
        if ok == 0 { continue; } // no media / not ready
        let mut total = 0u64;
        unsafe { GetDiskFreeSpaceExW(w.as_ptr(), std::ptr::null_mut(), &mut total, std::ptr::null_mut()) };
        out.push(DriveInfo {
            key: format!("vol-{serial:08x}"), id: format!("{letter}:"), root: PathBuf::from(root),
            fs: from(&fsn), removable: t == DRIVE_REMOVABLE, label: from(&label), total_bytes: total,
        });
    }
    out
}

/// Linux/macOS stand-in used for development and tests: real block-device mounts from /proc.
#[cfg(not(windows))]
pub fn detect() -> Vec<DriveInfo> {
    let Ok(text) = std::fs::read_to_string("/proc/self/mountinfo") else { return Vec::new() };
    let mut out: Vec<DriveInfo> = Vec::new();
    for l in text.lines() {
        let Some((pre, post)) = l.split_once(" - ") else { continue };
        let mp = pre.split(' ').nth(4).unwrap_or("").replace("\\040", " ");
        let mut it = post.split(' ');
        let (fs, src) = (it.next().unwrap_or(""), it.next().unwrap_or(""));
        if !src.starts_with("/dev/") || !matches!(fs, "ext4" | "xfs" | "btrfs" | "ntfs" | "ntfs3" | "fuseblk" | "exfat" | "vfat" | "f2fs") { continue; }
        if out.iter().any(|d| d.key == format!("dev-{src}")) { continue; }
        out.push(DriveInfo { key: format!("dev-{src}"), id: mp.clone(), root: PathBuf::from(&mp), fs: fs.to_string(), removable: false, label: src.to_string(), total_bytes: 0 });
    }
    out
}
