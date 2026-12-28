//! Updating Seekr from inside the app.
//!
//! Seekr asks its own GitHub releases (over HTTPS, nowhere else) for the latest release and downloads its
//! installer (`Seekr-Setup.exe`). The installer is checked against the SHA-256 checksum published next to it
//! (`Seekr-Setup.exe.sha256`); on any mismatch nothing is installed. Before installing, the settings are
//! copied to a backup folder. The installer then runs silently over the installed
//! app and Seekr starts again. If anything fails before the installer starts, the current version is untouched.
//! The index and settings live in the app data folder, which the installer never touches.
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub const REPO: &str = "offclmmt29/seekr-releases";
/// The version of this build. The build workflow sets SEEKR_VERSION; a plain `cargo build` uses Cargo.toml.
pub const VERSION: &str = match option_env!("SEEKR_VERSION") {
    Some(v) => v,
    None => env!("CARGO_PKG_VERSION"),
};

pub fn default_api() -> String { format!("https://api.github.com/repos/{REPO}/releases/latest") }

#[derive(Clone, Serialize, Default, Debug)]
pub struct UpdateInfo {
    /// idle, checking, ok, avail, dl, installing, fail
    pub state: String,
    pub current: String,
    pub latest: String,
    pub size: u64,
    pub done: u64,
    pub error: String,
}

#[derive(Clone, Debug)]
struct Found { version: String, setup_url: String, sha_url: String, size: u64 }

pub struct Updater {
    info: Mutex<UpdateInfo>,
    found: Mutex<Option<Found>>,
    cancel: AtomicBool,
    api: String,
    dir: PathBuf,
    /// Only the real releases repository is trusted for downloads; tests point this at a local server.
    strict: bool,
}

fn parse_ver(s: &str) -> Option<Vec<u64>> {
    let v: Option<Vec<u64>> = s.trim().trim_start_matches(['v', 'V']).split('.').map(|p| p.parse().ok()).collect();
    v.filter(|v| !v.is_empty())
}

/// Is `a` a newer version than `b`?
pub fn is_newer(a: &str, b: &str) -> bool {
    match (parse_ver(a), parse_ver(b)) {
        (Some(mut x), Some(mut y)) => {
            let n = x.len().max(y.len());
            x.resize(n, 0);
            y.resize(n, 0);
            x > y
        }
        _ => false,
    }
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(10))
        .timeout_read(Duration::from_secs(30))
        .user_agent("Seekr-updater")
        .build()
}

fn explain(e: ureq::Error) -> String {
    match e {
        ureq::Error::Status(404, _) => "No update has been published yet.".into(),
        ureq::Error::Status(403 | 429, _) => "The update server is busy right now. Try again in a few minutes.".into(),
        ureq::Error::Status(c, _) => format!("The update server answered with error {c}."),
        ureq::Error::Transport(t) => format!("Can't reach the update server. Check your internet connection. ({t})"),
    }
}

impl Updater {
    pub fn new(dir: PathBuf, api: String) -> Arc<Updater> {
        let strict = api == default_api();
        Self::build(dir, api, strict)
    }

    /// Always applies the rule that downloads must come from this project's own GitHub releases (used by tests).
    pub fn new_strict(dir: PathBuf, api: String) -> Arc<Updater> { Self::build(dir, api, true) }

    fn build(dir: PathBuf, api: String, strict: bool) -> Arc<Updater> {
        Arc::new(Updater {
            info: Mutex::new(UpdateInfo { state: "idle".into(), current: VERSION.into(), ..Default::default() }),
            found: Mutex::new(None),
            cancel: AtomicBool::new(false),
            api,
            dir,
            strict,
        })
    }

    pub fn info(&self) -> UpdateInfo { self.info.lock().unwrap().clone() }

    fn set(&self, f: impl FnOnce(&mut UpdateInfo)) { f(&mut self.info.lock().unwrap()) }

    fn fail(&self, msg: String) {
        if let Some(data) = self.dir.parent() { crate::errorlog::record(data, &format!("update: {msg}")); }
        self.set(|i| { i.state = "fail".into(); i.error = msg; })
    }

    fn busy(&self) -> bool { matches!(self.info().state.as_str(), "checking" | "dl" | "installing") }

    // ---- checking ----

    fn latest(&self) -> Result<Found, String> {
        let resp = agent().get(&self.api).set("Accept", "application/vnd.github+json").call().map_err(explain)?;
        let v: serde_json::Value = resp.into_json().map_err(|e| format!("The update server sent something Seekr can't read ({e})."))?;
        let tag = v["tag_name"].as_str().ok_or("The latest release has no version number.")?;
        if parse_ver(tag).is_none() { return Err(format!("The latest release has a version Seekr doesn't understand ({tag}).")); }
        let asset = |name: &str| -> Option<(String, u64)> {
            v["assets"].as_array()?.iter().find(|a| a["name"] == name).and_then(|a| Some((a["browser_download_url"].as_str()?.to_string(), a["size"].as_u64().unwrap_or(0))))
        };
        let (setup_url, size) = asset("Seekr-Setup.exe").ok_or("The latest release has no installer (Seekr-Setup.exe).")?;
        let (sha_url, _) = asset("Seekr-Setup.exe.sha256").ok_or("The latest release has no checksum file, so Seekr will not install it.")?;
        if self.strict {
            let ok = format!("https://github.com/{REPO}/releases/download/");
            if !setup_url.starts_with(&ok) || !sha_url.starts_with(&ok) { return Err("The release points to a download that Seekr doesn't trust.".into()); }
        }
        Ok(Found { version: tag.trim_start_matches(['v', 'V']).to_string(), setup_url, sha_url, size })
    }

    /// Looks for a newer version and waits for the answer.
    pub fn check_now(&self) {
        if self.busy() { return; }
        self.set(|i| { i.state = "checking".into(); i.error.clear(); });
        match self.latest() {
            Ok(f) => {
                let newer = is_newer(&f.version, VERSION);
                self.set(|i| {
                    i.state = if newer { "avail" } else { "ok" }.into();
                    i.latest = f.version.clone();
                    i.size = f.size;
                    i.done = 0;
                });
                *self.found.lock().unwrap() = if newer { Some(f) } else { None };
            }
            Err(e) => self.fail(e),
        }
    }

    /// Like `check_now`, but treats the newest release as installable even if it is not newer (used by the build's own test).
    pub fn check_anyway(&self) -> Result<UpdateInfo, String> {
        let f = self.latest()?;
        self.set(|i| { i.state = "avail".into(); i.latest = f.version.clone(); i.size = f.size; });
        *self.found.lock().unwrap() = Some(f);
        Ok(self.info())
    }

    pub fn check(self: &Arc<Self>) {
        let me = self.clone();
        std::thread::spawn(move || me.check_now());
    }

    // ---- downloading ----

    /// Downloads the newest version and checks it. Returns the path of the checked file.
    pub fn download_now(&self) -> Result<PathBuf, String> {
        let f = self.found.lock().unwrap().clone().ok_or("There is no update to download. Check for updates first.")?;
        std::fs::create_dir_all(&self.dir).map_err(|e| format!("Can't create the update folder ({e})."))?;
        let part = self.dir.join("Seekr-Setup.exe.part");
        let fin = self.dir.join("Seekr-Setup.exe");
        let _ = std::fs::remove_file(&part);
        let _ = std::fs::remove_file(&fin);
        self.cancel.store(false, Ordering::Relaxed);
        self.set(|i| { i.state = "dl".into(); i.error.clear(); i.done = 0; i.size = f.size; });

        let result = (|| -> Result<(), String> {
            let wanted = {
                let t = agent().get(&f.sha_url).call().map_err(explain)?.into_string().map_err(|e| format!("Couldn't read the checksum file ({e})."))?;
                let w = t.split_whitespace().next().unwrap_or("").to_ascii_lowercase();
                if w.len() != 64 || !w.bytes().all(|b| b.is_ascii_hexdigit()) { return Err("The checksum file in the release is not valid.".into()); }
                w
            };
            let resp = agent().get(&f.setup_url).call().map_err(explain)?;
            let mut rd = resp.into_reader();
            let mut out = std::fs::File::create(&part).map_err(|e| format!("Can't write the update file ({e})."))?;
            let (mut hash, mut buf, mut total, mut head) = (Sha256::new(), vec![0u8; 64 * 1024], 0u64, [0u8; 2]);
            loop {
                if self.cancel.load(Ordering::Relaxed) { return Err("cancelled".into()); }
                let n = rd.read(&mut buf).map_err(|e| format!("The download was interrupted ({e})."))?;
                if n == 0 { break; }
                if total == 0 { head = [buf[0], *buf.get(1).unwrap_or(&0)]; }
                hash.update(&buf[..n]);
                out.write_all(&buf[..n]).map_err(|e| format!("Can't write the update file ({e})."))?;
                total += n as u64;
                self.set(|i| i.done = total);
            }
            out.flush().map_err(|e| format!("Can't write the update file ({e})."))?;
            drop(out);
            if f.size > 0 && total != f.size { return Err(format!("The download is incomplete ({total} of {} bytes).", f.size)); }
            if &head != b"MZ" { return Err("The downloaded file is not a Windows program.".into()); }
            let got: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
            if got != wanted { return Err("The download is damaged: its checksum does not match. Nothing was installed.".into()); }
            std::fs::rename(&part, &fin).map_err(|e| format!("Can't finish the update file ({e})."))
        })();

        match result {
            Ok(()) => Ok(fin),
            Err(e) => {
                let _ = std::fs::remove_file(&part);
                if e == "cancelled" {
                    self.set(|i| { i.state = "avail".into(); i.done = 0; });
                } else {
                    self.fail(e.clone());
                }
                Err(e)
            }
        }
    }

    pub fn cancel(&self) { self.cancel.store(true, Ordering::Relaxed); }

    /// Download, check and install, then call `restart` (which should close this copy of Seekr).
    pub fn install(self: &Arc<Self>, restart: impl FnOnce() + Send + 'static) {
        if self.busy() { return; }
        let me = self.clone();
        std::thread::spawn(move || {
            if me.found.lock().unwrap().is_none() {
                me.check_now();
                if me.info().state != "avail" { return; }
            }
            let Ok(new) = me.download_now() else { return };
            me.set(|i| i.state = "installing".into());
            let cur = match std::env::current_exe() { Ok(c) => c, Err(e) => return me.fail(format!("Can't find where Seekr is installed ({e}).")) };
            let data = me.dir.parent().map(Path::to_path_buf).unwrap_or_else(|| me.dir.clone());
            if let Err(e) = backup_settings(&data) { return me.fail(e); }
            match run_installer(&new, &cur) {
                Ok(()) => restart(),
                Err(e) => me.fail(e),
            }
        });
    }
}

/// Copies the settings (saved searches and options) to `<data>/backup/<version>-<time>/` and keeps the last 3.
/// The search index is not copied: it is rebuilt from the drives.
pub fn backup_settings(data: &Path) -> Result<PathBuf, String> {
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let root = data.join("backup");
    let dest = root.join(format!("{VERSION}-{stamp}"));
    std::fs::create_dir_all(&dest).map_err(|e| format!("Couldn't back up your settings, so nothing was installed ({e})."))?;
    if let Ok(rd) = std::fs::read_dir(data) {
        for e in rd.flatten() {
            let p = e.path();
            if p.is_file() && p.extension().is_some_and(|x| x == "json") {
                std::fs::copy(&p, dest.join(e.file_name())).map_err(|e| format!("Couldn't back up your settings, so nothing was installed ({e})."))?;
            }
        }
    }
    let mut old: Vec<PathBuf> = std::fs::read_dir(&root).map(|r| r.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect()).unwrap_or_default();
    old.sort_by_key(|p| std::fs::metadata(p).and_then(|m| m.modified()).ok());
    while old.len() > 3 { let _ = std::fs::remove_dir_all(old.remove(0)); }
    Ok(dest)
}

/// Runs the installer silently over the installed app, then starts Seekr again once it has finished.
/// The caller closes this copy right after, so the installer can replace its files.
pub fn run_installer(setup: &Path, current: &Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let line = format!(r#"/C start /wait "" "{}" /S & start "" "{}" --wait-for {}"#, setup.display(), current.display(), std::process::id());
        std::process::Command::new("cmd.exe").raw_arg(line).creation_flags(0x0800_0000).spawn()
            .map(|_| ()).map_err(|e| format!("Couldn't start the installer ({e}). Your current version was kept."))
    }
    #[cfg(not(windows))]
    {
        let _ = (setup, current);
        Err("Updates can only be installed on Windows.".into())
    }
}

/// Kept so an older leftover `seekr.exe.old` from the previous kind of update is removed.
pub fn clean_old() {
    if let Ok(exe) = std::env::current_exe() {
        let mut n = exe.file_name().map(|s| s.to_os_string()).unwrap_or_default();
        n.push(".old");
        let _ = std::fs::remove_file(exe.with_file_name(n));
    }
}

/// A freshly updated Seekr starts with `--wait-for <pid>` so the old copy has closed before this one
/// starts (otherwise the one-copy-only rule would send it away).
pub fn wait_for_exit(pid: u32) {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE};
        let h = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
        if !h.is_null() {
            WaitForSingleObject(h, 20_000);
            CloseHandle(h);
        }
    }
    #[cfg(not(windows))]
    let _ = pid;
}
