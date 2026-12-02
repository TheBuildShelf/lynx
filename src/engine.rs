//! Capture engine. One always-on ffmpeg pipeline (Windows Graphics Capture -> GPU encoder)
//! writes 1-second MPEG-TS segments to a temp folder. Instant replay = stitch the last N
//! segments; recording = stitch everything since you pressed record. No re-encode on save.

use crate::audio::{self, AudioSpec};
use crate::config::{data_dir, Config};
use crate::winapi::{self, WinInfo};
use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

pub fn cmd(path: &Path) -> Command {
    #[allow(unused_mut)]
    let mut c = Command::new(path);
    #[cfg(windows)]
    c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    c
}

#[derive(Default)]
pub struct State {
    child: Option<Child>,
    stop_audio: Option<Arc<AtomicBool>>,
    started_at: Option<Instant>,
    rec_start_idx: Option<u64>,
    run_key: String,
    auto_started: bool,
    last_auto: Option<Instant>,
    log: VecDeque<String>,
    pub recording_since: Option<Instant>,
    pub rec_bytes: u64,
    pub error: Option<String>,
    pub toast: Option<(String, Instant)>,
    pub avail_enc: Vec<String>,
    pub enc_checked: bool,
    pub ffmpeg: Option<PathBuf>,
    pub pending_jobs: u32,
    pub library_rev: u64,
    pub dl_progress: Option<(u64, u64)>,
    pub source_label: String,
}

pub struct Shared {
    pub cfg: Mutex<Config>,
    pub cfg_rev: AtomicU64,
    pub st: Mutex<State>,
    pub ctx: Mutex<Option<eframe::egui::Context>>,
}

#[derive(Clone)]
pub struct Engine(pub Arc<Shared>);

fn seg_dir() -> PathBuf { data_dir().join("buffer") }
fn jobs_dir() -> PathBuf { data_dir().join("jobs") }

pub fn find_ffmpeg() -> Option<PathBuf> {
    let name = if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" };
    let mut cands = vec![];
    if let Ok(exe) = std::env::current_exe() { if let Some(d) = exe.parent() { cands.push(d.join(name)); } }
    cands.push(data_dir().join("ffmpeg").join(name));
    for c in cands { if c.is_file() { return Some(c); } }
    let ok = cmd(Path::new(name)).arg("-version").stdout(Stdio::null()).stderr(Stdio::null()).status().map(|s| s.success()).unwrap_or(false);
    ok.then(|| PathBuf::from(name))
}

/// Make arbitrary text safe to drop into an ffmpeg filter option as a regex.
fn rx_safe(s: &str, max_units: usize) -> String {
    let mut out = String::new();
    let mut units = 0;
    for ch in s.chars() {
        if units >= max_units { break; }
        if ch.is_ascii_alphanumeric() || ch == ' ' || ch == '-' || ch == '_' { out.push(ch); units += 1; }
        else { for _ in 0..ch.len_utf16() { out.push('.'); units += 1; } }
    }
    out
}

fn is_video(p: &Path) -> bool {
    matches!(p.extension().and_then(|e| e.to_str()), Some("mp4") | Some("mkv"))
}

impl Engine {
    pub fn new(cfg: Config) -> Self {
        let e = Engine(Arc::new(Shared {
            cfg: Mutex::new(cfg),
            cfg_rev: AtomicU64::new(0),
            st: Mutex::new(State::default()),
            ctx: Mutex::new(None),
        }));
        e.0.st.lock().unwrap().ffmpeg = find_ffmpeg();
        let _ = std::fs::create_dir_all(seg_dir());
        let _ = std::fs::create_dir_all(jobs_dir());
        if let Ok(rd) = std::fs::read_dir(jobs_dir()) { for d in rd.flatten() { let _ = std::fs::remove_dir_all(d.path()); } }
        e.detect_encoders();
        let m = e.clone();
        std::thread::spawn(move || m.monitor());
        e
    }

    fn repaint(&self) { if let Some(c) = self.0.ctx.lock().unwrap().as_ref() { c.request_repaint(); } }

    pub fn toast(&self, msg: impl Into<String>) {
        self.0.st.lock().unwrap().toast = Some((msg.into(), Instant::now()));
        self.repaint();
    }

    pub fn cue(&self, freq: u32, ms: u32) { if self.cfg().sounds { winapi::beep(freq, ms); } }

    pub fn cfg(&self) -> Config { self.0.cfg.lock().unwrap().clone() }
    pub fn rev(&self) -> u64 { self.0.cfg_rev.load(Ordering::SeqCst) }

    /// Engine-side change (bumps the revision so the UI reloads its copy).
    pub fn update_cfg(&self, f: impl FnOnce(&mut Config)) {
        { let mut c = self.0.cfg.lock().unwrap(); f(&mut c); c.save(); }
        self.0.cfg_rev.fetch_add(1, Ordering::SeqCst);
    }
    /// UI-side change (no revision bump).
    pub fn set_cfg(&self, c: Config) { c.save(); *self.0.cfg.lock().unwrap() = c; }

    pub fn is_recording(&self) -> bool { self.0.st.lock().unwrap().recording_since.is_some() }
    pub fn is_running(&self) -> bool { self.0.st.lock().unwrap().child.is_some() }

    // ---------- encoder detection ----------
    pub fn detect_encoders(&self) {
        let Some(ff) = self.0.st.lock().unwrap().ffmpeg.clone() else { return };
        let me = self.clone();
        std::thread::spawn(move || {
            let mut avail = vec![];
            for enc in ["h264_nvenc", "h264_amf", "h264_qsv", "hevc_nvenc", "hevc_amf", "hevc_qsv"] {
                let ok = cmd(&ff)
                    .args(["-hide_banner", "-loglevel", "error", "-f", "lavfi", "-i", "color=c=black:s=640x360:r=30:d=0.3",
                           "-pix_fmt", "nv12", "-c:v", enc, "-f", "null", "-"])
                    .stdout(Stdio::null()).stderr(Stdio::null()).status().map(|s| s.success()).unwrap_or(false);
                if ok { avail.push(enc.to_string()); }
            }
            {
                let mut st = me.0.st.lock().unwrap();
                st.avail_enc = avail;
                st.enc_checked = true;
            }
            me.repaint();
            me.apply();
        });
    }

    fn pick_encoder(cfg: &Config, avail: &[String]) -> String {
        let codec = if cfg.codec == "hevc" { "hevc" } else { "h264" };
        let cpu = if codec == "hevc" { "libx265" } else { "libx264" }.to_string();
        match cfg.encoder.as_str() {
            "cpu" => cpu,
            "auto" => ["nvenc", "amf", "qsv"].iter().map(|v| format!("{codec}_{v}")).find(|n| avail.contains(n)).unwrap_or(cpu),
            v => format!("{codec}_{v}"),
        }
    }

    pub fn encoder_summary(&self) -> String {
        let st = self.0.st.lock().unwrap();
        if !st.enc_checked { return "detecting…".into(); }
        Self::pick_encoder(&self.cfg(), &st.avail_enc)
    }

    // ---------- pipeline control ----------
    pub fn apply(&self) {
        let wanted = self.cfg().buffer_enabled || self.is_recording();
        let running = self.is_running();
        let ready = self.0.st.lock().unwrap().enc_checked;
        if wanted && !running && ready { self.start_pipeline(); }
        if !wanted && running { self.stop_pipeline(); }
    }

    pub fn restart(&self) {
        if self.is_recording() { return; }
        self.stop_pipeline();
        self.apply();
    }

    /// Restart the pipeline if capture-relevant settings changed since it started.
    pub fn maybe_restart(&self) {
        let key = self.cfg().pipeline_key();
        let (running, differs) = { let st = self.0.st.lock().unwrap(); (st.child.is_some(), st.run_key != key) };
        if running && differs {
            if self.is_recording() { self.toast("Capture settings apply after you stop recording"); } else { self.restart(); }
        }
    }

    pub fn stop_pipeline(&self) {
        let mut st = self.0.st.lock().unwrap();
        if let Some(f) = st.stop_audio.take() { f.store(true, Ordering::SeqCst); }
        if let Some(mut c) = st.child.take() { let _ = c.kill(); let _ = c.wait(); }
        st.started_at = None;
        st.auto_started = false;
    }

    fn start_pipeline(&self) {
        let cfg = self.cfg();
        let (ff, avail) = { let st = self.0.st.lock().unwrap(); (st.ffmpeg.clone(), st.avail_enc.clone()) };
        let Some(ff) = ff else {
            self.0.st.lock().unwrap().error = Some("FFmpeg not found. Open Settings and click “Download FFmpeg”.".into());
            return;
        };
        let enc = Self::pick_encoder(&cfg, &avail);

        // ----- source -----
        let (src, app_pid, label) = if cfg.source_kind == "window" {
            let Some(w) = winapi::find_window(&cfg.win_exe, &cfg.win_title) else {
                self.0.st.lock().unwrap().error = Some(format!("Couldn't find a window for {}. Open it, then pick it again on the Capture tab.", if cfg.win_exe.is_empty() { "the selected app" } else { &cfg.win_exe }));
                return;
            };
            (format!("window_exe=^{}$:window_title=(?i)^{}.*", rx_safe(&w.exe, 80), rx_safe(&w.title, 24)), Some(w.pid), w.exe.clone())
        } else {
            (format!("monitor_idx={}", cfg.monitor), None, format!("Screen {}", cfg.monitor + 1))
        };

        let dir = seg_dir();
        let _ = std::fs::create_dir_all(&dir);
        if let Ok(rd) = std::fs::read_dir(&dir) { for f in rd.flatten() { let _ = std::fs::remove_file(f.path()); } }

        // ----- audio -----
        let app_pid = if cfg.audio_app_only { app_pid } else { None };
        let spec = AudioSpec {
            system: cfg.audio_system && app_pid.is_none(),
            app_pid,
            mic: cfg.audio_mic,
            gain_system: cfg.gain_system,
            gain_mic: cfg.gain_mic,
        };
        let has_audio = spec.any();

        // ----- ffmpeg args -----
        let fps = cfg.fps;
        let mut a: Vec<String> = vec!["-hide_banner".into(), "-loglevel".into(), "warning".into(), "-y".into()];
        let push = |a: &mut Vec<String>, xs: &[&str]| a.extend(xs.iter().map(|s| s.to_string()));
        if has_audio {
            push(&mut a, &["-thread_queue_size", "1024", "-f", "f32le", "-ar", &audio::RATE.to_string(), "-ac", &audio::CH.to_string(), "-i", "pipe:0"]);
        }
        let cursor = if cfg.cursor { 1 } else { 0 };
        let graph = if cfg.source_kind != "window" && cfg.compat_capture {
            let sc = match cfg.scale.as_str() { "1440p" => ",scale=-2:1440", "1080p" => ",scale=-2:1080", "720p" => ",scale=-2:720", _ => "" };
            format!("ddagrab=output_idx={}:framerate={fps}:draw_mouse={cursor},hwdownload,format=bgra{sc},format=nv12[v]", cfg.monitor)
        } else {
            let canvas = match cfg.scale.as_str() {
                "1440p" => ":width=2560:height=1440:resize_mode=scale_aspect",
                "1080p" => ":width=1920:height=1080:resize_mode=scale_aspect",
                "720p" => ":width=1280:height=720:resize_mode=scale_aspect",
                _ => ":width=-2:height=-2",
            };
            format!("gfxcapture={src}:max_framerate={fps}:capture_cursor={cursor}{canvas},hwdownload,format=bgra,fps={fps},format=nv12[v]")
        };
        push(&mut a, &["-filter_complex", &graph, "-map", "[v]"]);
        if has_audio { push(&mut a, &["-map", "0:a", "-c:a", "aac", "-b:a", "160k", "-af", "aresample=async=1"]); }
        let b = format!("{}M", cfg.bitrate_mbps);
        let bs = format!("{}M", cfg.bitrate_mbps * 2);
        match enc.as_str() {
            "h264_nvenc" | "hevc_nvenc" => push(&mut a, &["-c:v", &enc, "-preset", "p4", "-rc", "cbr", "-b:v", &b, "-maxrate", &b, "-bufsize", &bs]),
            "h264_amf" | "hevc_amf" => push(&mut a, &["-c:v", &enc, "-quality", "speed", "-rc", "cbr", "-b:v", &b, "-maxrate", &b, "-bufsize", &bs]),
            "h264_qsv" | "hevc_qsv" => push(&mut a, &["-c:v", &enc, "-preset", "veryfast", "-b:v", &b, "-maxrate", &b]),
            other => push(&mut a, &["-c:v", other, "-preset", "ultrafast", "-b:v", &b, "-maxrate", &b, "-bufsize", &bs, "-pix_fmt", "yuv420p"]),
        }
        let g = fps.to_string();
        push(&mut a, &["-g", &g, "-force_key_frames", "expr:gte(t,n_forced*1)",
                       "-f", "segment", "-segment_time", "1", "-segment_format", "mpegts",
                       "-reset_timestamps", "1", "-segment_start_number", "0"]);
        a.push(dir.join("seg%06d.ts").to_string_lossy().replace('\\', "/"));

        let mut c = cmd(&ff);
        c.args(&a).stdin(if has_audio { Stdio::piped() } else { Stdio::null() }).stdout(Stdio::null()).stderr(Stdio::piped());
        match c.spawn() {
            Ok(mut child) => {
                let mut st = self.0.st.lock().unwrap();
                st.error = None;
                st.log.clear();
                st.run_key = cfg.pipeline_key();
                st.source_label = label;
                if let Some(err) = child.stderr.take() {
                    let me = self.clone();
                    std::thread::spawn(move || {
                        for l in BufReader::new(err).lines().map_while(Result::ok) {
                            let mut st = me.0.st.lock().unwrap();
                            st.log.push_back(l);
                            if st.log.len() > 14 { st.log.pop_front(); }
                        }
                    });
                }
                if has_audio {
                    if let Some(stdin) = child.stdin.take() {
                        let stop = Arc::new(AtomicBool::new(false));
                        st.stop_audio = Some(stop.clone());
                        audio::spawn(spec, stdin, stop);
                    }
                }
                st.child = Some(child);
                st.started_at = Some(Instant::now());
            }
            Err(e) => { self.0.st.lock().unwrap().error = Some(format!("Couldn't start FFmpeg: {e}")); }
        }
        self.repaint();
    }

    // ---------- segments ----------
    fn segments() -> Vec<(u64, PathBuf)> {
        let mut v: Vec<(u64, PathBuf)> = std::fs::read_dir(seg_dir()).into_iter().flatten().flatten()
            .filter_map(|e| {
                let p = e.path();
                let n = p.file_stem()?.to_str()?.strip_prefix("seg")?.parse::<u64>().ok()?;
                (p.extension()? == "ts").then_some((n, p))
            }).collect();
        v.sort();
        v
    }

    fn monitor(&self) {
        let mut tick: u64 = 0;
        loop {
            std::thread::sleep(Duration::from_millis(500));
            tick += 1;
            let cfg = self.cfg();

            // ---- pipeline exited? ----
            let mut exited: Option<(String, bool, bool, Option<u64>, bool)> = None; // (tail, long_run, was_recording, rec_start, auto)
            {
                let mut st = self.0.st.lock().unwrap();
                let mut gone = false;
                if let Some(c) = st.child.as_mut() { if let Ok(Some(_)) = c.try_wait() { gone = true; } }
                if gone {
                    let tail = st.log.iter().rev().take(5).cloned().collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join("\n");
                    let long = st.started_at.map(|t| t.elapsed() > Duration::from_secs(5)).unwrap_or(false);
                    exited = Some((tail, long, st.recording_since.is_some(), st.rec_start_idx, st.auto_started));
                    st.child = None;
                    st.started_at = None;
                    if let Some(f) = st.stop_audio.take() { f.store(true, Ordering::SeqCst); }
                    st.recording_since = None;
                    st.rec_start_idx = None;
                    st.auto_started = false;
                }
            }
            if let Some((tail, long, was_rec, start, auto)) = exited {
                if was_rec {
                    if let Some(s) = start {
                        let segs: Vec<_> = Self::segments().into_iter().filter(|(i, _)| *i >= s).collect();
                        let job = snapshot(&segs);
                        self.0.st.lock().unwrap().pending_jobs += 1;
                        let me = self.clone();
                        std::thread::spawn(move || me.finish_job(job, "Recording"));
                    }
                    self.toast("Capture source closed – recording saved");
                }
                if long {
                    // normal end (window closed / game quit)
                    if auto { self.update_cfg(|c| c.buffer_enabled = false); }
                    else if !was_rec { self.0.st.lock().unwrap().error = Some("Capture ended (the window may have closed). Toggle Instant replay to start again.".into()); self.update_cfg(|c| c.buffer_enabled = false); }
                } else {
                    let hint = if tail.contains("No such filter") { "\nYour FFmpeg is too old for window capture. Open Settings → Download FFmpeg to update.".to_string() } else { String::new() };
                    self.0.st.lock().unwrap().error = Some(format!("Capture failed to start.\n{tail}{hint}"));
                    self.update_cfg(|c| c.buffer_enabled = false);
                }
                self.repaint();
                continue;
            }

            // ---- prune old segments + live size ----
            {
                let mut st = self.0.st.lock().unwrap();
                if st.child.is_some() {
                    let segs = Self::segments();
                    if let Some(&(last, _)) = segs.last() {
                        let by_buffer = last.saturating_sub(cfg.replay_secs as u64 + 6);
                        let keep_from = match st.rec_start_idx {
                            Some(r) => if cfg.buffer_enabled { r.min(by_buffer) } else { r },
                            None => by_buffer,
                        };
                        let rec_start = st.rec_start_idx;
                        let mut bytes = 0u64;
                        for (i, p) in segs {
                            if i < keep_from { let _ = std::fs::remove_file(&p); }
                            else if let Some(r) = rec_start { if i >= r { bytes += std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0); } }
                        }
                        st.rec_bytes = bytes;
                    }
                }
            }

            // ---- auto-capture when a watched app is running ----
            if cfg.auto_watch && tick % 4 == 0 && !self.is_running() && !cfg.auto_exes.trim().is_empty() {
                let can = self.0.st.lock().unwrap().last_auto.map(|t| t.elapsed() > Duration::from_secs(20)).unwrap_or(true);
                if can {
                    let wanted: Vec<String> = cfg.auto_exes.split(|c| c == ',' || c == ';').map(|s| s.trim().to_lowercase()).filter(|s| !s.is_empty()).collect();
                    if let Some(w) = winapi::list_windows().into_iter().find(|w| wanted.contains(&w.exe.to_lowercase())) {
                        self.0.st.lock().unwrap().last_auto = Some(Instant::now());
                        self.update_cfg(|c| { c.source_kind = "window".into(); c.win_exe = w.exe.clone(); c.win_title = w.title.clone(); c.buffer_enabled = true; });
                        self.apply();
                        self.0.st.lock().unwrap().auto_started = true;
                        self.toast(format!("Capturing {}", w.exe));
                    }
                }
            }
        }
    }

    // ---------- actions ----------
    pub fn start_record(&self) {
        if self.is_recording() { return; }
        {
            let mut st = self.0.st.lock().unwrap();
            st.error = None;
            st.recording_since = Some(Instant::now());
            st.rec_start_idx = Some(Self::segments().last().map(|s| s.0).unwrap_or(0));
            st.rec_bytes = 0;
        }
        self.apply();
        if !self.is_running() {
            let mut st = self.0.st.lock().unwrap();
            st.recording_since = None; st.rec_start_idx = None;
            return;
        }
        self.cue(880, 90);
        self.toast("Recording started");
    }

    pub fn stop_record(&self) {
        let start = {
            let mut st = self.0.st.lock().unwrap();
            if st.recording_since.is_none() { return; }
            st.recording_since = None;
            st.rec_start_idx.take()
        };
        let Some(start) = start else { return };
        self.cue(520, 120);
        self.0.st.lock().unwrap().pending_jobs += 1;
        let me = self.clone();
        std::thread::spawn(move || {
            // wait briefly for the in-progress segment to finish so the tail isn't cut off
            let last_now = Self::segments().last().map(|s| s.0).unwrap_or(0);
            let t0 = Instant::now();
            while t0.elapsed() < Duration::from_millis(1600) && Self::segments().last().map(|s| s.0).unwrap_or(0) == last_now {
                std::thread::sleep(Duration::from_millis(100));
            }
            let mut segs: Vec<_> = Self::segments().into_iter().filter(|(i, _)| *i >= start).collect();
            if me.cfg().buffer_enabled { segs.pop(); } // still being written; pipeline keeps running
            let job = snapshot(&segs);
            me.apply(); // stops the pipeline if the replay buffer is off
            me.finish_job(job, "Recording");
        });
        self.repaint();
    }

    pub fn toggle_record(&self) { if self.is_recording() { self.stop_record() } else { self.start_record() } }

    pub fn save_replay(&self) {
        if !self.is_running() { self.toast("Turn on Instant replay first"); return; }
        let n = self.cfg().replay_secs as usize;
        let mut segs = Self::segments();
        segs.pop();
        let take = segs.len().saturating_sub(n);
        let segs = segs.split_off(take);
        if segs.is_empty() { self.toast("Buffer is still filling – try again in a second"); return; }
        let job = snapshot(&segs);
        self.0.st.lock().unwrap().pending_jobs += 1;
        let me = self.clone();
        std::thread::spawn(move || me.finish_job(job, "Replay"));
    }

    pub fn screenshot(&self) {
        let Some(ff) = self.0.st.lock().unwrap().ffmpeg.clone() else { return };
        if !self.is_running() { self.toast("Start capture first (turn on Instant replay or record)"); return; }
        let mut segs = Self::segments();
        if segs.len() > 1 { segs.pop(); }
        let Some((_, seg)) = segs.pop() else { self.toast("Not ready yet – try again in a second"); return };
        let out_dir = self.cfg().out_dir;
        let _ = std::fs::create_dir_all(&out_dir);
        let out = out_dir.join(format!("Screenshot_{}.png", chrono::Local::now().format("%Y-%m-%d_%H-%M-%S")));
        let me = self.clone();
        std::thread::spawn(move || {
            let copy = jobs_dir().join(format!("shot_{}.ts", chrono::Local::now().format("%H%M%S%3f")));
            let src = if std::fs::hard_link(&seg, &copy).is_ok() || std::fs::copy(&seg, &copy).is_ok() { copy.clone() } else { seg };
            let ok = cmd(&ff).args(["-hide_banner", "-loglevel", "error", "-y", "-sseof", "-0.15", "-i"]).arg(&src)
                .args(["-update", "1"]).arg(&out).stdout(Stdio::null()).stderr(Stdio::null()).status().map(|s| s.success()).unwrap_or(false);
            let _ = std::fs::remove_file(&copy);
            if ok { me.cue(1500, 50); me.toast(format!("Saved {}", out.file_name().unwrap().to_string_lossy())); } else { me.toast("Screenshot failed"); }
        });
    }

    pub fn set_buffer(&self, on: bool) {
        self.update_cfg(|c| c.buffer_enabled = on);
        self.0.st.lock().unwrap().error = None;
        self.apply();
    }

    pub fn pick_window(&self, w: &WinInfo) {
        self.update_cfg(|c| { c.source_kind = "window".into(); c.win_exe = w.exe.clone(); c.win_title = w.title.clone(); });
        self.maybe_restart();
    }

    // ---------- saving ----------
    fn finish_job(&self, job: Option<PathBuf>, prefix: &str) {
        let cfg = self.cfg();
        let result = (|| -> Result<PathBuf, String> {
            let job = job.ok_or("nothing to save")?;
            let ff = self.0.st.lock().unwrap().ffmpeg.clone().ok_or("ffmpeg missing")?;
            std::fs::create_dir_all(&cfg.out_dir).map_err(|e| e.to_string())?;
            let ext = if cfg.container == "mkv" { "mkv" } else { "mp4" };
            let out = cfg.out_dir.join(format!("{prefix}_{}.{ext}", chrono::Local::now().format("%Y-%m-%d_%H-%M-%S")));
            let mut files: Vec<_> = std::fs::read_dir(&job).map_err(|e| e.to_string())?.flatten().map(|e| e.path()).collect();
            files.sort();
            let list: String = files.iter().map(|f| format!("file '{}'\n", f.to_string_lossy().replace('\\', "/"))).collect();
            let lp = job.join("list.txt");
            std::fs::write(&lp, list).map_err(|e| e.to_string())?;
            let mut c = cmd(&ff);
            c.args(["-hide_banner", "-loglevel", "error", "-y", "-f", "concat", "-safe", "0", "-i"]).arg(&lp)
                .args(["-c", "copy", "-bsf:a", "aac_adtstoasc"]);
            if cfg.codec == "hevc" && ext == "mp4" { c.args(["-tag:v", "hvc1"]); }
            if ext == "mp4" { c.args(["-movflags", "+faststart"]); }
            let o = c.arg(&out).stdout(Stdio::null()).stderr(Stdio::piped()).output().map_err(|e| e.to_string())?;
            let _ = std::fs::remove_dir_all(&job);
            if o.status.success() { Ok(out) } else { Err(String::from_utf8_lossy(&o.stderr).lines().last().unwrap_or("ffmpeg failed").to_string()) }
        })();
        {
            let mut st = self.0.st.lock().unwrap();
            st.pending_jobs = st.pending_jobs.saturating_sub(1);
            st.library_rev += 1;
        }
        match result {
            Ok(p) => {
                self.cue(1200, 70);
                self.toast(format!("Saved {}", p.file_name().unwrap().to_string_lossy()));
                enforce_cap(&cfg, &p);
            }
            Err(e) => self.toast(format!("Save failed: {e}")),
        }
    }

    // ---------- clip tools ----------
    pub fn probe_duration(&self, path: &Path) -> Option<f64> {
        let ff = self.0.st.lock().unwrap().ffmpeg.clone()?;
        let o = cmd(&ff).args(["-hide_banner", "-i"]).arg(path).stdout(Stdio::null()).stderr(Stdio::piped()).output().ok()?;
        let s = String::from_utf8_lossy(&o.stderr);
        let d = s.split("Duration: ").nth(1)?.split(',').next()?.trim().to_string();
        let mut p = d.split(':');
        let (h, m, sec) = (p.next()?.parse::<f64>().ok()?, p.next()?.parse::<f64>().ok()?, p.next()?.parse::<f64>().ok()?);
        Some(h * 3600.0 + m * 60.0 + sec)
    }

    fn run_tool(&self, label: &str, args: Vec<String>, out: PathBuf) {
        let Some(ff) = self.0.st.lock().unwrap().ffmpeg.clone() else { return };
        self.0.st.lock().unwrap().pending_jobs += 1;
        let me = self.clone();
        let label = label.to_string();
        std::thread::spawn(move || {
            let r = cmd(&ff).args(["-hide_banner", "-loglevel", "error", "-y"]).args(&args).arg(&out)
                .stdout(Stdio::null()).stderr(Stdio::piped()).output();
            {
                let mut st = me.0.st.lock().unwrap();
                st.pending_jobs = st.pending_jobs.saturating_sub(1);
                st.library_rev += 1;
            }
            match r {
                Ok(o) if o.status.success() => { me.cue(1200, 70); me.toast(format!("{label}: saved {}", out.file_name().unwrap().to_string_lossy())); enforce_cap(&me.cfg(), &out); }
                Ok(o) => me.toast(format!("{label} failed: {}", String::from_utf8_lossy(&o.stderr).lines().last().unwrap_or("error"))),
                Err(e) => me.toast(format!("{label} failed: {e}")),
            }
        });
    }

    fn sibling(path: &Path, suffix: &str, ext: &str) -> PathBuf {
        let stem = path.file_stem().unwrap_or_default().to_string_lossy();
        path.with_file_name(format!("{stem}_{suffix}.{ext}"))
    }

    pub fn trim(&self, path: &Path, start: f64, end: f64) {
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("mp4").to_string();
        let args = vec!["-ss".into(), format!("{start:.2}"), "-to".into(), format!("{end:.2}"), "-i".into(), path.to_string_lossy().to_string(),
                        "-c".into(), "copy".into(), "-avoid_negative_ts".into(), "make_zero".into()];
        self.run_tool("Trim", args, Self::sibling(path, "trim", &ext));
    }

    pub fn vertical(&self, path: &Path) {
        let args = vec!["-i".into(), path.to_string_lossy().to_string(), "-vf".into(), "crop=ih*9/16:ih,scale=1080:1920".into(),
                        "-c:v".into(), "libx264".into(), "-preset".into(), "veryfast".into(), "-crf".into(), "20".into(),
                        "-pix_fmt".into(), "yuv420p".into(), "-c:a".into(), "aac".into(), "-b:a".into(), "160k".into(), "-movflags".into(), "+faststart".into()];
        self.run_tool("Vertical 9:16", args, Self::sibling(path, "vertical", "mp4"));
    }

    pub fn compress(&self, path: &Path, target_mb: u32) {
        let Some(dur) = self.probe_duration(path) else { self.toast("Couldn't read clip length"); return };
        let kbps = (((target_mb as f64 * 8192.0 * 0.93) / dur.max(1.0)) - 128.0).max(100.0) as u32;
        let args = vec!["-i".into(), path.to_string_lossy().to_string(), "-c:v".into(), "libx264".into(), "-preset".into(), "veryfast".into(),
                        "-b:v".into(), format!("{kbps}k"), "-maxrate".into(), format!("{kbps}k"), "-bufsize".into(), format!("{}k", kbps * 2),
                        "-pix_fmt".into(), "yuv420p".into(), "-c:a".into(), "aac".into(), "-b:a".into(), "128k".into(), "-movflags".into(), "+faststart".into()];
        self.run_tool(&format!("Compress to {target_mb} MB"), args, Self::sibling(path, &format!("{target_mb}MB"), "mp4"));
    }

    // ---------- ffmpeg download ----------
    pub fn download_ffmpeg(&self) {
        let me = self.clone();
        me.0.st.lock().unwrap().dl_progress = Some((0, 0));
        std::thread::spawn(move || {
            let r = (|| -> Result<PathBuf, String> {
                let url = "https://github.com/BtbN/FFmpeg-Builds/releases/download/latest/ffmpeg-master-latest-win64-gpl.zip";
                let resp = ureq::get(url).call().map_err(|e| e.to_string())?;
                let total = resp.headers().get("content-length").and_then(|v| v.to_str().ok()).and_then(|s| s.parse::<u64>().ok()).unwrap_or(0);
                let dir = data_dir().join("ffmpeg");
                std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
                let zip_path = dir.join("download.zip");
                let mut f = std::fs::File::create(&zip_path).map_err(|e| e.to_string())?;
                let mut rd = resp.into_body().into_reader();
                let mut buf = vec![0u8; 256 * 1024];
                let mut got = 0u64;
                loop {
                    let n = std::io::Read::read(&mut rd, &mut buf).map_err(|e| e.to_string())?;
                    if n == 0 { break; }
                    f.write_all(&buf[..n]).map_err(|e| e.to_string())?;
                    got += n as u64;
                    me.0.st.lock().unwrap().dl_progress = Some((got, total));
                    me.repaint();
                }
                drop(f);
                let mut z = zip::ZipArchive::new(std::fs::File::open(&zip_path).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
                let idx = (0..z.len()).find(|&i| z.by_index(i).map(|e| e.name().map(|n| n.ends_with("bin/ffmpeg.exe")).unwrap_or(false)).unwrap_or(false)).ok_or("ffmpeg.exe not in archive")?;
                let out = dir.join("ffmpeg.exe");
                let mut entry = z.by_index(idx).map_err(|e| e.to_string())?;
                std::io::copy(&mut entry, &mut std::fs::File::create(&out).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
                let _ = std::fs::remove_file(&zip_path);
                Ok(out)
            })();
            let mut st = me.0.st.lock().unwrap();
            st.dl_progress = None;
            match r {
                Ok(p) => { st.ffmpeg = Some(p); st.error = None; st.enc_checked = false; drop(st); me.detect_encoders(); me.toast("FFmpeg ready"); }
                Err(e) => { st.error = Some(format!("FFmpeg download failed: {e}")); drop(st); me.repaint(); }
            }
        });
    }
}

/// Hard-link (or copy) segments into a private job folder so pruning can't remove them.
fn snapshot(segs: &[(u64, PathBuf)]) -> Option<PathBuf> {
    if segs.is_empty() { return None; }
    let job = jobs_dir().join(chrono::Local::now().format("%H%M%S%3f").to_string());
    std::fs::create_dir_all(&job).ok()?;
    for (i, p) in segs {
        let dst = job.join(format!("seg{i:06}.ts"));
        if std::fs::hard_link(p, &dst).is_err() { let _ = std::fs::copy(p, &dst); }
    }
    Some(job)
}

/// Delete the oldest clips until the output folder fits the storage cap (never the newest file).
fn enforce_cap(cfg: &Config, keep: &Path) {
    if cfg.storage_cap_gb == 0 { return; }
    let cap = cfg.storage_cap_gb as u64 * 1_000_000_000;
    let mut files: Vec<_> = std::fs::read_dir(&cfg.out_dir).into_iter().flatten().flatten()
        .filter(|e| is_video(&e.path()))
        .filter_map(|e| { let m = e.metadata().ok()?; Some((m.modified().ok()?, m.len(), e.path())) }).collect();
    files.sort_by_key(|f| f.0);
    let mut total: u64 = files.iter().map(|f| f.1).sum();
    for (_, size, p) in files {
        if total <= cap { break; }
        if p == keep { continue; }
        if std::fs::remove_file(&p).is_ok() { total = total.saturating_sub(size); }
    }
}
