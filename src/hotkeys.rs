use crate::config::HotkeyCfg;
use crate::engine::Engine;
use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use std::collections::HashMap;
use std::str::FromStr;
use std::sync::{Arc, Mutex};

pub const KEYS: &[&str] = &[
    "F1","F2","F3","F4","F5","F6","F7","F8","F9","F10","F11","F12",
    "Insert","Delete","Home","End","PageUp","PageDown","Pause","ScrollLock",
    "KeyA","KeyB","KeyC","KeyD","KeyE","KeyF","KeyG","KeyH","KeyI","KeyJ","KeyK","KeyL","KeyM",
    "KeyN","KeyO","KeyP","KeyQ","KeyR","KeyS","KeyT","KeyU","KeyV","KeyW","KeyX","KeyY","KeyZ",
];

#[derive(Clone, Copy, PartialEq)]
pub enum Action { Record, Replay, Shot }

fn build(h: &HotkeyCfg) -> Option<HotKey> {
    let mut m = Modifiers::empty();
    if h.ctrl { m |= Modifiers::CONTROL; }
    if h.alt { m |= Modifiers::ALT; }
    if h.shift { m |= Modifiers::SHIFT; }
    let code = Code::from_str(&h.key).ok()?;
    Some(HotKey::new(if m.is_empty() { None } else { Some(m) }, code))
}

pub struct Hotkeys {
    mgr: GlobalHotKeyManager,
    active: Vec<HotKey>,
    map: Arc<Mutex<HashMap<u32, Action>>>,
}

impl Hotkeys {
    /// Create on the UI thread (Windows delivers hotkey messages to it).
    pub fn new(engine: Engine) -> Result<Self, String> {
        let mgr = GlobalHotKeyManager::new().map_err(|e| e.to_string())?;
        let map: Arc<Mutex<HashMap<u32, Action>>> = Arc::new(Mutex::new(HashMap::new()));
        let m2 = map.clone();
        std::thread::spawn(move || {
            let rx = GlobalHotKeyEvent::receiver();
            while let Ok(ev) = rx.recv() {
                if ev.state != HotKeyState::Pressed { continue; }
                let a = m2.lock().unwrap().get(&ev.id).copied();
                match a {
                    Some(Action::Record) => engine.toggle_record(),
                    Some(Action::Replay) => engine.save_replay(),
                    Some(Action::Shot) => engine.screenshot(),
                    None => {}
                }
            }
        });
        Ok(Self { mgr, active: vec![], map })
    }

    /// (Re)register all hotkeys; returns an error text if any is taken by another app.
    pub fn set(&mut self, list: &[(&HotkeyCfg, Action)]) -> Option<String> {
        for h in self.active.drain(..) { let _ = self.mgr.unregister(h); }
        let mut map = HashMap::new();
        let mut err = None;
        for (cfg, act) in list {
            if let Some(h) = build(cfg) {
                match self.mgr.register(h) {
                    Ok(_) => { map.insert(h.id(), *act); self.active.push(h); }
                    Err(_) => err = Some(format!("{} is already used by another app", cfg.label())),
                }
            }
        }
        *self.map.lock().unwrap() = map;
        err
    }
}
