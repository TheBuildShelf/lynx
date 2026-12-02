//! Auto-updater: checks the latest GitHub release, downloads the installer in the background,
//! then lets the user restart into the new version with one click (silent install).

use crate::config::data_dir;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const REPO: &str = "TheBuildShelf/marten";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Clone, PartialEq)]
pub enum Status {
    Idle,
    Checking,
    UpToDate,
    Downloading(u64, u64),
    Ready(PathBuf, String), // installer path, new version
    Error(String),
}

#[derive(Clone)]
pub struct Updater {
    pub status: Arc<Mutex<Status>>,
    pub auto: Arc<Mutex<bool>>,
    ctx: Arc<Mutex<Option<eframe::egui::Context>>>,
}

fn parse(v: &str) -> Vec<u64> {
    v.trim_start_matches('v').split('.').map(|p| p.chars().take_while(|c| c.is_ascii_digit()).collect::<String>().parse().unwrap_or(0)).collect()
}

fn newer(remote: &str, local: &str) -> bool { parse(remote) > parse(local) }

impl Updater {
    pub fn new(ctx: eframe::egui::Context, auto: bool) -> Self {
        let u = Updater { status: Arc::new(Mutex::new(Status::Idle)), auto: Arc::new(Mutex::new(auto)), ctx: Arc::new(Mutex::new(Some(ctx))) };
        // clean up installers from older versions
        if let Ok(rd) = std::fs::read_dir(data_dir().join("updates")) { for f in rd.flatten() { if f.path().extension().map(|e| e == "part").unwrap_or(false) { let _ = std::fs::remove_file(f.path()); } } }
        let me = u.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(8));
            loop {
                if *me.auto.lock().unwrap() { me.run_check(); }
                std::thread::sleep(Duration::from_secs(6 * 3600));
            }
        });
        u
    }

    fn set(&self, s: Status) {
        *self.status.lock().unwrap() = s;
        if let Some(c) = self.ctx.lock().unwrap().as_ref() { c.request_repaint(); }
    }

    pub fn get(&self) -> Status { self.status.lock().unwrap().clone() }

    /// Manual "check now" (also downloads if an update is found).
    pub fn check_now(&self) {
        if matches!(self.get(), Status::Checking | Status::Downloading(..)) { return; }
        let me = self.clone();
        std::thread::spawn(move || me.run_check());
    }

    fn run_check(&self) {
        if matches!(self.get(), Status::Checking | Status::Downloading(..) | Status::Ready(..)) { return; }
        self.set(Status::Checking);
        match self.check_and_download() {
            Ok(Some((p, v))) => self.set(Status::Ready(p, v)),
            Ok(None) => self.set(Status::UpToDate),
            Err(e) => self.set(Status::Error(e)),
        }
    }

    fn check_and_download(&self) -> Result<Option<(PathBuf, String)>, String> {
        let url = format!("https://api.github.com/repos/{REPO}/releases/latest");
        let mut resp = ureq::get(&url).header("User-Agent", "Marten-Updater").header("Accept", "application/vnd.github+json").call().map_err(|e| e.to_string())?;
        let body = resp.body_mut().read_to_string().map_err(|e| e.to_string())?;
        let v: serde_json::Value = serde_json::from_str(&body).map_err(|e| e.to_string())?;
        let tag = v["tag_name"].as_str().ok_or("no release found")?.to_string();
        if !newer(&tag, VERSION) { return Ok(None); }
        let asset = v["assets"].as_array().and_then(|a| a.iter().find(|x| x["name"].as_str() == Some("Marten-Setup.exe")))
            .and_then(|x| x["browser_download_url"].as_str()).ok_or("release has no installer yet")?.to_string();
        let ver = tag.trim_start_matches('v').to_string();

        let dir = data_dir().join("updates");
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let dest = dir.join(format!("Marten-Setup-{ver}.exe"));
        if dest.is_file() { return Ok(Some((dest, ver))); }
        let part = dir.join(format!("Marten-Setup-{ver}.part"));
        let resp = ureq::get(&asset).header("User-Agent", "Marten-Updater").call().map_err(|e| e.to_string())?;
        let total = resp.headers().get("content-length").and_then(|v| v.to_str().ok()).and_then(|s| s.parse::<u64>().ok()).unwrap_or(0);
        let mut rd = resp.into_body().into_reader();
        let mut f = std::fs::File::create(&part).map_err(|e| e.to_string())?;
        let mut buf = vec![0u8; 256 * 1024];
        let mut got = 0u64;
        loop {
            let n = rd.read(&mut buf).map_err(|e| e.to_string())?;
            if n == 0 { break; }
            f.write_all(&buf[..n]).map_err(|e| e.to_string())?;
            got += n as u64;
            self.set(Status::Downloading(got, total));
        }
        drop(f);
        if total > 0 && got != total { let _ = std::fs::remove_file(&part); return Err("download was incomplete".into()); }
        std::fs::rename(&part, &dest).map_err(|e| e.to_string())?;
        // keep only the newest installer
        if let Ok(rd) = std::fs::read_dir(&dir) { for e in rd.flatten() { if e.path() != dest { let _ = std::fs::remove_file(e.path()); } } }
        Ok(Some((dest, ver)))
    }

    /// Launch the downloaded installer silently; it closes Marten, updates, and relaunches it.
    pub fn install(&self, installer: &PathBuf) -> bool {
        let mut c = std::process::Command::new(installer);
        c.args(["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/CLOSEAPPLICATIONS"]);
        #[cfg(windows)]
        { use std::os::windows::process::CommandExt; c.creation_flags(0x0800_0000 | 0x0000_0008); } // no window, detached
        c.spawn().is_ok()
    }
}
