use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Serialize, Deserialize, Clone, PartialEq)]
pub struct HotkeyCfg {
    pub key: String,
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
}

impl HotkeyCfg {
    pub fn new(key: &str) -> Self { Self { key: key.into(), ctrl: false, alt: false, shift: false } }
    pub fn label(&self) -> String {
        let mut s = String::new();
        if self.ctrl { s += "Ctrl+"; }
        if self.alt { s += "Alt+"; }
        if self.shift { s += "Shift+"; }
        s + self.key.strip_prefix("Key").unwrap_or(&self.key)
    }
}

#[derive(Serialize, Deserialize, Clone, PartialEq)]
#[serde(default)]
pub struct Config {
    pub out_dir: PathBuf,
    // video
    pub preset: String, // performance | balanced | quality | custom
    pub fps: u32,
    pub bitrate_mbps: u32,
    pub scale: String,  // native | 1440p | 1080p | 720p
    pub codec: String,  // h264 | hevc
    pub encoder: String, // auto | nvenc | amf | qsv | cpu
    pub container: String, // mp4 | mkv
    pub cursor: bool,
    pub compat_capture: bool, // use Desktop Duplication instead of Windows Graphics Capture for screens
    // source
    pub source_kind: String, // screen | window
    pub monitor: u32,
    pub win_exe: String,
    pub win_title: String,
    // audio
    pub audio_system: bool,
    pub audio_app_only: bool,
    pub audio_mic: bool,
    pub gain_system: f32,
    pub gain_mic: f32,
    // replay + behaviour
    pub replay_secs: u32,
    pub buffer_enabled: bool,
    pub sounds: bool,
    pub tray: bool,
    pub start_hidden: bool,
    pub storage_cap_gb: u32, // 0 = unlimited
    pub auto_watch: bool,
    pub auto_exes: String,
    pub auto_update: bool,
    pub theme: String,
    // hotkeys
    pub hk_record: HotkeyCfg,
    pub hk_replay: HotkeyCfg,
    pub hk_shot: HotkeyCfg,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            out_dir: dirs::video_dir().unwrap_or_else(|| PathBuf::from(".")).join("Lynx"),
            preset: "balanced".into(),
            fps: 60,
            bitrate_mbps: 18,
            scale: "1080p".into(),
            codec: "h264".into(),
            encoder: "auto".into(),
            container: "mp4".into(),
            cursor: true,
            compat_capture: false,
            source_kind: "screen".into(),
            monitor: 0,
            win_exe: String::new(),
            win_title: String::new(),
            audio_system: true,
            audio_app_only: false,
            audio_mic: false,
            gain_system: 1.0,
            gain_mic: 1.0,
            replay_secs: 30,
            buffer_enabled: true,
            sounds: true,
            tray: true,
            start_hidden: false,
            storage_cap_gb: 0,
            auto_watch: false,
            auto_exes: String::new(),
            auto_update: true,
            theme: "amber".to_string(),
            hk_record: HotkeyCfg::new("F9"),
            hk_replay: HotkeyCfg::new("F10"),
            hk_shot: HotkeyCfg::new("F11"),
        }
    }
}

impl Config {
    /// Fields that require restarting the capture pipeline when they change.
    pub fn pipeline_key(&self) -> String {
        format!("{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}", self.fps, self.bitrate_mbps, self.scale, self.codec, self.encoder, self.cursor, self.compat_capture,
            self.source_kind, self.monitor, self.win_exe, self.win_title, self.audio_system, self.audio_app_only, self.audio_mic, self.gain_system, self.gain_mic)
    }
    pub fn apply_preset(&mut self, p: &str) {
        self.preset = p.into();
        match p {
            "performance" => { self.fps = 30; self.scale = "720p".into(); self.bitrate_mbps = 8; }
            "balanced" => { self.fps = 60; self.scale = "1080p".into(); self.bitrate_mbps = 18; }
            "quality" => { self.fps = 60; self.scale = "native".into(); self.bitrate_mbps = 40; }
            _ => {}
        }
    }
}

pub fn data_dir() -> PathBuf {
    dirs::data_local_dir().unwrap_or_else(std::env::temp_dir).join("Lynx")
}

fn cfg_path() -> PathBuf {
    dirs::config_dir().unwrap_or_else(|| PathBuf::from(".")).join("Lynx").join("config.json")
}

impl Config {
    pub fn load() -> Self {
        std::fs::read_to_string(cfg_path()).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
    }
    pub fn save(&self) {
        let p = cfg_path();
        if let Some(d) = p.parent() { let _ = std::fs::create_dir_all(d); }
        if let Ok(s) = serde_json::to_string_pretty(self) { let _ = std::fs::write(p, s); }
    }
}
