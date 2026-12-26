//! Updating Seekr from inside the app.
//!
//! Seekr asks the public releases repository for its latest release, downloads `seekr.exe` from it,
//! checks the download against the `seekr.exe.sha256` file published next to it, swaps it in for the
//! running exe and starts the new one. The index and settings live in the app data folder and are not touched.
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
struct Found { version: String, exe_url: String, sha_url: String, size: u64 }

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

    fn fail(&self, msg: String) { self.set(|i| { i.state = "fail".into(); i.error = msg; }) }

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
        let (exe_url, size) = asset("seekr.exe").ok_or("The latest release has no seekr.exe.")?;
        let (sha_url, _) = asset("seekr.exe.sha256").ok_or("The latest release has no seekr.exe.sha256 file to check the download against.")?;
        if self.strict {
            let ok = format!("https://github.com/{REPO}/releases/download/");
            if !exe_url.starts_with(&ok) || !sha_url.starts_with(&ok) { return Err("The release points to a download that Seekr doesn't trust.".into()); }
        }
        Ok(Found { version: tag.trim_start_matches(['v', 'V']).to_string(), exe_url, sha_url, size })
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
        let part = self.dir.join("seekr-new.exe.part");
        let fin = self.dir.join("seekr-new.exe");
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
            let resp = agent().get(&f.exe_url).call().map_err(explain)?;
            let mut rd = resp.into_reader();
            let mut out = std::fs::File::create(&part).map_err(|e| format!("Can't write the update file ({e})."))?;
            let (mut hash, mut buf, mut total) = (Sha256::new(), vec![0u8; 64 * 1024], 0u64);
            let mut head = [0u8; 2];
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
            if let Err(e) = install_files(&cur, &new) { return me.fail(e); }
            match std::process::Command::new(&cur).arg("--wait-for").arg(std::process::id().to_string()).spawn() {
                Ok(_) => restart(),
                Err(e) => me.fail(format!("The update is installed, but Seekr could not start again ({e}). Please start it yourself.")),
            }
        });
    }
}

/// Puts `new` in place of the (possibly running) exe `current`. Windows lets a running exe be renamed but not
/// overwritten, so the old one is moved aside first. On any failure the old one is put back.
pub fn install_files(current: &Path, new: &Path) -> Result<(), String> {
    let old = old_name(current);
    let dir = current.parent().map_or_else(String::new, |d| d.display().to_string());
    let _ = std::fs::remove_file(&old);
    std::fs::rename(current, &old).map_err(|e| format!("Seekr can't replace itself in {dir} ({e}). Move seekr.exe to a folder you can write to, then try again."))?;
    if let Err(e) = std::fs::copy(new, current) {
        let _ = std::fs::remove_file(current);
        let _ = std::fs::rename(&old, current);
        return Err(format!("Couldn't put the new version in place ({e}). Your current version was kept."));
    }
    let _ = std::fs::remove_file(new);
    Ok(())
}

pub fn old_name(exe: &Path) -> PathBuf {
    let mut n = exe.file_name().map(|s| s.to_os_string()).unwrap_or_default();
    n.push(".old");
    exe.with_file_name(n)
}

/// At start: remove the leftover copy of the previous version.
pub fn clean_old() {
    if let Ok(exe) = std::env::current_exe() { let _ = std::fs::remove_file(old_name(&exe)); }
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
