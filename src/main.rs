#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod audio;
mod config;
mod engine;
mod hotkeys;
mod updater;
mod winapi;

use config::{Config, HotkeyCfg};
use eframe::egui::{self, Color32, CornerRadius, RichText, Stroke, Vec2};
use engine::Engine;
use hotkeys::{Action, Hotkeys, KEYS};
use updater::{Status as UpdStatus, Updater};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime};

const BG: Color32 = Color32::from_rgb(18, 9, 31);
const SIDE: Color32 = Color32::from_rgb(24, 14, 40);
const LINE: Color32 = Color32::from_rgb(52, 36, 82);
const CARD: Color32 = Color32::from_rgb(30, 20, 50);
const CARD_HI: Color32 = Color32::from_rgb(44, 30, 72);
const TEXT: Color32 = Color32::from_rgb(235, 235, 240);
const DIM: Color32 = Color32::from_rgb(140, 140, 152);
const ACCENT: Color32 = Color32::from_rgb(167, 139, 250);
const RED: Color32 = Color32::from_rgb(244, 63, 94);
const GREEN: Color32 = Color32::from_rgb(52, 211, 153);

static QUITTING: AtomicBool = AtomicBool::new(false);

#[derive(PartialEq, Clone, Copy)]
enum Tab { Capture, Library, Settings }

struct Clip { path: PathBuf, size: u64, modified: SystemTime }

struct App {
    eng: Engine,
    hk: Option<Hotkeys>,
    hk_err: Option<String>,
    cfg: Config,
    seen_rev: u64,
    tab: Tab,
    windows: Vec<winapi::WinInfo>,
    win_refreshed: Option<Instant>,
    clips: Vec<Clip>,
    clips_rev: u64,
    clips_scan: Option<Instant>,
    sel: Option<PathBuf>,
    sel_dur: Option<f64>,
    trim: (f64, f64),
    confirm_delete: Option<PathBuf>,
    tray_ok: bool,
    upd: Updater,
    compact: bool,
    dock: bool,
    #[cfg(windows)]
    _tray: Option<tray_icon::TrayIcon>,
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        style(&cc.egui_ctx);
        let cfg = Config::load();
        let eng = Engine::new(cfg.clone());
        *eng.0.ctx.lock().unwrap() = Some(cc.egui_ctx.clone());
        let (hk, hk_err) = match Hotkeys::new(eng.clone()) {
            Ok(h) => (Some(h), None),
            Err(e) => (None, Some(format!("Hotkeys unavailable: {e}"))),
        };
        #[cfg(windows)]
        let tray = if cfg.tray { make_tray(&eng, &cc.egui_ctx) } else { None };
        #[cfg(windows)]
        let tray_ok = tray.is_some();
        #[cfg(not(windows))]
        let tray_ok = false;
        let cfg_auto_update = cfg.auto_update;
        let mut app = Self {
            seen_rev: eng.rev(), eng, hk, hk_err, cfg, tab: Tab::Capture,
            windows: vec![], win_refreshed: None, clips: vec![], clips_rev: u64::MAX, clips_scan: None,
            sel: None, sel_dur: None, trim: (0.0, 0.0), confirm_delete: None, tray_ok,
            upd: Updater::new(cc.egui_ctx.clone(), cfg_auto_update), compact: false, dock: false,
            #[cfg(windows)] _tray: tray,
        };
        app.rebind();
        app.eng.apply(); // starts the replay buffer if it was on
        app
    }

    fn rebind(&mut self) {
        let c = &self.cfg;
        if let Some(h) = self.hk.as_mut() {
            if let Some(e) = h.set(&[(&c.hk_record, Action::Record), (&c.hk_replay, Action::Replay), (&c.hk_shot, Action::Shot)]) {
                self.hk_err = Some(e);
            } else { self.hk_err = None; }
        }
    }

    fn refresh_windows(&mut self) {
        self.windows = winapi::list_windows();
        self.windows.sort_by(|a, b| a.exe.to_lowercase().cmp(&b.exe.to_lowercase()));
        self.win_refreshed = Some(Instant::now());
    }

    fn scan_clips(&mut self, rev: u64) {
        let mut v: Vec<Clip> = std::fs::read_dir(&self.cfg.out_dir).into_iter().flatten().flatten()
            .filter(|e| matches!(e.path().extension().and_then(|x| x.to_str()), Some("mp4") | Some("mkv")))
            .filter_map(|e| { let m = e.metadata().ok()?; Some(Clip { path: e.path(), size: m.len(), modified: m.modified().ok()? }) }).collect();
        v.sort_by(|a, b| b.modified.cmp(&a.modified));
        self.clips = v;
        self.clips_rev = rev;
        self.clips_scan = Some(Instant::now());
    }
}

fn style(ctx: &egui::Context) {
    let mut v = egui::Visuals::dark();
    v.panel_fill = BG;
    v.window_fill = BG;
    v.extreme_bg_color = Color32::from_rgb(12, 6, 22);
    v.override_text_color = Some(TEXT);
    let r = CornerRadius::same(8);
    for w in [&mut v.widgets.noninteractive, &mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] { w.corner_radius = r; }
    v.widgets.inactive.bg_fill = CARD_HI;
    v.widgets.inactive.weak_bg_fill = CARD_HI;
    v.widgets.hovered.bg_fill = Color32::from_rgb(64, 46, 100);
    v.widgets.hovered.weak_bg_fill = Color32::from_rgb(64, 46, 100);
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, LINE);
    v.widgets.inactive.bg_stroke = Stroke::NONE;
    v.widgets.hovered.bg_stroke = Stroke::new(1.0, ACCENT.gamma_multiply(0.5));
    v.selection.bg_fill = ACCENT.gamma_multiply(0.30);
    v.selection.stroke = Stroke::new(1.0, ACCENT);
    ctx.set_visuals(v);
    ctx.global_style_mut(|s| {
        s.spacing.item_spacing = Vec2::new(8.0, 9.0);
        s.spacing.slider_width = 200.0;
        s.spacing.button_padding = Vec2::new(12.0, 7.0);
    });
}

fn card(ui: &mut egui::Ui, title: &str, add: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new().fill(CARD).stroke(Stroke::new(1.0, LINE)).corner_radius(CornerRadius::same(14)).inner_margin(egui::Margin::same(16)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(Vec2::new(3.0, 12.0), egui::Sense::hover());
            ui.painter().rect_filled(r, CornerRadius::same(2), ACCENT);
            ui.label(RichText::new(title.to_uppercase()).size(11.0).color(DIM).strong());
        });
        ui.add_space(4.0);
        add(ui);
    });
    ui.add_space(6.0);
}

fn pill(ui: &mut egui::Ui, on: bool, label: &str) -> egui::Response {
    let b = egui::Button::new(RichText::new(label).size(13.0).color(if on { Color32::from_rgb(20, 8, 44) } else { TEXT }).strong())
        .fill(if on { ACCENT } else { CARD_HI }).corner_radius(CornerRadius::same(16)).min_size(Vec2::new(0.0, 28.0));
    ui.add(b)
}

fn switch(ui: &mut egui::Ui, on: &mut bool) -> egui::Response {
    let size = Vec2::new(38.0, 21.0);
    let (rect, mut resp) = ui.allocate_exact_size(size, egui::Sense::click());
    if resp.clicked() { *on = !*on; resp.mark_changed(); }
    let t = ui.ctx().animate_bool_responsive(resp.id, *on);
    let bg = Color32::from_rgb(58, 58, 66).lerp_to_gamma(ACCENT, t);
    ui.painter().rect_filled(rect, CornerRadius::same(11), bg);
    let x = rect.left() + 10.5 + t * (size.x - 21.0);
    ui.painter().circle_filled(egui::pos2(x, rect.center().y), 7.5, Color32::WHITE);
    resp
}

fn row_switch(ui: &mut egui::Ui, label: &str, on: &mut bool) -> bool {
    let mut ch = false;
    ui.horizontal(|ui| {
        ui.label(label);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| { ch = switch(ui, on).changed(); });
    });
    ch
}

fn chips<T: PartialEq + Clone>(ui: &mut egui::Ui, cur: &mut T, opts: &[(T, &str)]) -> bool {
    let mut ch = false;
    ui.horizontal_wrapped(|ui| {
        for (v, l) in opts {
            if pill(ui, *cur == *v, l).clicked() { *cur = v.clone(); ch = true; }
        }
    });
    ch
}

fn set_compact(ctx: &egui::Context, on: bool) {
    use egui::{ViewportCommand as V, WindowLevel};
    if on {
        ctx.send_viewport_cmd(V::MinInnerSize(Vec2::new(300.0, 50.0)));
        ctx.send_viewport_cmd(V::InnerSize(Vec2::new(500.0, 64.0)));
        ctx.send_viewport_cmd(V::Decorations(false));
        ctx.send_viewport_cmd(V::WindowLevel(WindowLevel::AlwaysOnTop));
    } else {
        ctx.send_viewport_cmd(V::WindowLevel(WindowLevel::Normal));
        ctx.send_viewport_cmd(V::Decorations(true));
        ctx.send_viewport_cmd(V::MinInnerSize(Vec2::new(680.0, 520.0)));
        ctx.send_viewport_cmd(V::InnerSize(Vec2::new(860.0, 720.0)));
    }
}

fn set_dock(ctx: &egui::Context, on: bool) {
    use egui::{ViewportCommand as V, WindowLevel};
    if on {
        let ms = ctx.input(|i| i.viewport().monitor_size).unwrap_or(Vec2::new(1920.0, 1080.0));
        let (w, h) = (60.0, 340.0);
        ctx.send_viewport_cmd(V::MinInnerSize(Vec2::new(w, 100.0)));
        ctx.send_viewport_cmd(V::InnerSize(Vec2::new(w, h)));
        ctx.send_viewport_cmd(V::Decorations(false));
        ctx.send_viewport_cmd(V::WindowLevel(WindowLevel::AlwaysOnTop));
        ctx.send_viewport_cmd(V::OuterPosition(egui::pos2(ms.x - w - 2.0, ((ms.y - h) / 2.0).max(0.0))));
    } else {
        set_compact(ctx, false);
    }
}

fn s(x: &str) -> String { x.to_string() }

fn open_path(p: &Path) {
    #[cfg(windows)] { let _ = std::process::Command::new("explorer").arg(p).spawn(); }
    #[cfg(not(windows))] { let _ = std::process::Command::new("xdg-open").arg(p).spawn(); }
}
fn reveal(p: &Path) {
    #[cfg(windows)] { let _ = std::process::Command::new("explorer").arg(format!("/select,{}", p.display())).spawn(); }
    #[cfg(not(windows))] { open_path(p.parent().unwrap_or(p)); }
}

fn fmt_dur(secs: f64) -> String {
    let t = secs as u64;
    if t >= 3600 { format!("{}:{:02}:{:02}", t / 3600, (t / 60) % 60, t % 60) } else { format!("{:02}:{:02}", t / 60, t % 60) }
}

fn ago(t: SystemTime) -> String {
    let d = SystemTime::now().duration_since(t).unwrap_or_default().as_secs();
    if d < 90 { "just now".into() } else if d < 5400 { format!("{} min ago", d / 60) } else if d < 172800 { format!("{} h ago", d / 3600) } else { format!("{} d ago", d / 86400) }
}

fn hotkey_row(ui: &mut egui::Ui, label: &str, h: &mut HotkeyCfg) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(label).color(DIM));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            egui::ComboBox::from_id_salt(label).width(76.0)
                .selected_text(h.key.strip_prefix("Key").unwrap_or(&h.key).to_string())
                .show_ui(ui, |ui| { for k in KEYS { if ui.selectable_label(h.key == *k, k.strip_prefix("Key").unwrap_or(k)).clicked() { h.key = k.to_string(); } } });
            ui.toggle_value(&mut h.shift, "Shift");
            ui.toggle_value(&mut h.alt, "Alt");
            ui.toggle_value(&mut h.ctrl, "Ctrl");
        });
    });
}

#[cfg(windows)]
fn make_tray(eng: &Engine, ctx: &egui::Context) -> Option<tray_icon::TrayIcon> {
    use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
    use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
    // 32x32 amber disc
    let mut rgba = Vec::with_capacity(32 * 32 * 4);
    for y in 0..32 { for x in 0..32 {
        let (dx, dy) = (x as f32 - 15.5, y as f32 - 15.5);
        let d = (dx * dx + dy * dy).sqrt();
        if d < 14.0 { rgba.extend_from_slice(&[255, if d < 6.0 { 120 } else { 176 }, 32, 255]); } else { rgba.extend_from_slice(&[0, 0, 0, 0]); }
    } }
    let icon = Icon::from_rgba(rgba, 32, 32).ok()?;
    let show = MenuItem::with_id("show", "Open Lynx", true, None);
    let rec = MenuItem::with_id("rec", "Start / stop recording", true, None);
    let rep = MenuItem::with_id("rep", "Save instant replay", true, None);
    let shot = MenuItem::with_id("shot", "Screenshot", true, None);
    let quit = MenuItem::with_id("quit", "Quit", true, None);
    let menu = Menu::new();
    menu.append_items(&[&show, &rec, &rep, &shot, &PredefinedMenuItem::separator(), &quit]).ok()?;
    let tray = TrayIconBuilder::new().with_icon(icon).with_tooltip("Lynx").with_menu(Box::new(menu)).with_menu_on_left_click(false).build().ok()?;

    let show_win = {
        let ctx = ctx.clone();
        move || {
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            ctx.request_repaint();
        }
    };
    let (e1, sw1) = (eng.clone(), show_win.clone());
    MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |ev: MenuEvent| match ev.id.0.as_str() {
        "show" => sw1(),
        "rec" => e1.toggle_record(),
        "rep" => e1.save_replay(),
        "shot" => e1.screenshot(),
        "quit" => {
            QUITTING.store(true, Ordering::SeqCst);
            if e1.is_recording() { e1.stop_record(); for _ in 0..100 { std::thread::sleep(Duration::from_millis(100)); if e1.0.st.lock().unwrap().pending_jobs == 0 { break; } } }
            e1.stop_pipeline();
            std::process::exit(0);
        }
        _ => {}
    })));
    TrayIconEvent::set_event_handler(Some(move |ev: TrayIconEvent| {
        if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = ev { show_win(); }
    }));
    Some(tray)
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let eng = self.eng.clone();

        // close -> hide to tray
        if ctx.input(|i| i.viewport().close_requested()) && self.cfg.tray && self.tray_ok && !QUITTING.load(Ordering::SeqCst) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
        }

        // reload config if the engine changed it
        if eng.rev() != self.seen_rev { self.cfg = eng.cfg(); self.seen_rev = eng.rev(); }

        let (rec_since, rec_bytes, error, toast, ff, jobs, dl, lib_rev, src_label) = {
            let st = eng.0.st.lock().unwrap();
            (st.recording_since, st.rec_bytes, st.error.clone(), st.toast.clone().filter(|t| t.1.elapsed() < Duration::from_secs(4)),
             st.ffmpeg.clone(), st.pending_jobs, st.dl_progress, st.library_rev, st.source_label.clone())
        };
        let running = eng.is_running();
        if rec_since.is_some() || toast.is_some() || dl.is_some() || jobs > 0 { ctx.request_repaint_after(Duration::from_millis(250)); }

        // ---------- edge dock ----------
        if self.dock {
            let mut expand = false;
            egui::CentralPanel::default().frame(egui::Frame::new().fill(SIDE).stroke(Stroke::new(1.0, LINE)).corner_radius(CornerRadius::same(16)).inner_margin(egui::Margin::symmetric(8, 10))).show(ui, |ui| {
                let bar = ui.interact(ui.max_rect(), egui::Id::new("dock_drag"), egui::Sense::drag());
                if bar.drag_started() { ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag); }
                ui.vertical_centered(|ui| {
                    ui.spacing_mut().item_spacing.y = 8.0;
                    let recording = rec_since.is_some();
                    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(40.0), egui::Sense::click());
                    ui.painter().circle_stroke(rect.center(), 19.0, Stroke::new(2.0, if recording { RED } else { ACCENT }));
                    if recording { ui.painter().rect_filled(egui::Rect::from_center_size(rect.center(), Vec2::splat(14.0)), CornerRadius::same(3), RED); }
                    else { ui.painter().circle_filled(rect.center(), 12.0, RED); }
                    if resp.clicked() { eng.toggle_record(); }
                    ui.label(RichText::new(if let Some(t) = rec_since { fmt_dur(t.elapsed().as_secs_f64()) } else { s("Ready") }).size(11.0).color(if recording { RED } else { DIM }).strong());
                    let rl = if self.cfg.replay_secs < 60 { format!("{}s", self.cfg.replay_secs) } else { format!("{}m", self.cfg.replay_secs / 60) };
                    let b = egui::Button::new(RichText::new(rl).strong().size(12.0).color(Color32::from_rgb(20, 8, 44))).fill(ACCENT).corner_radius(CornerRadius::same(12)).min_size(Vec2::new(42.0, 32.0));
                    if ui.add_enabled(running, b).on_hover_text("Save instant replay").clicked() { eng.save_replay(); }
                    let b = egui::Button::new(RichText::new("Shot").size(12.0)).corner_radius(CornerRadius::same(12)).min_size(Vec2::new(42.0, 32.0));
                    if ui.add_enabled(running, b).on_hover_text("Screenshot").clicked() { eng.screenshot(); }
                    let b = egui::Button::new(RichText::new("Open").size(12.0)).corner_radius(CornerRadius::same(12)).min_size(Vec2::new(42.0, 32.0));
                    if ui.add(b).on_hover_text("Back to the full window").clicked() { expand = true; }
                });
            });
            if expand { self.dock = false; set_dock(&ctx, false); }
            if rec_since.is_some() { ctx.request_repaint_after(Duration::from_millis(250)); }
            return;
        }

        // ---------- mini bar ----------
        if self.compact {
            let mut expand = false;
            egui::CentralPanel::default().frame(egui::Frame::new().fill(SIDE).stroke(Stroke::new(1.0, LINE)).corner_radius(CornerRadius::same(14)).inner_margin(egui::Margin::symmetric(12, 10))).show(ui, |ui| {
                let bar = ui.interact(ui.max_rect(), egui::Id::new("minibar_drag"), egui::Sense::drag());
                if bar.drag_started() { ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag); }
                ui.horizontal_centered(|ui| {
                    let recording = rec_since.is_some();
                    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(38.0), egui::Sense::click());
                    ui.painter().circle_stroke(rect.center(), 18.0, Stroke::new(2.0, if recording { RED } else { ACCENT }));
                    if recording { ui.painter().rect_filled(egui::Rect::from_center_size(rect.center(), Vec2::splat(14.0)), CornerRadius::same(3), RED); }
                    else { ui.painter().circle_filled(rect.center(), 11.0, RED); }
                    if resp.clicked() { eng.toggle_record(); }
                    ui.label(RichText::new(if let Some(t) = rec_since { fmt_dur(t.elapsed().as_secs_f64()) } else { s("Ready") }).size(16.0).strong());
                    let rl = if self.cfg.replay_secs < 60 { format!("{}s", self.cfg.replay_secs) } else { format!("{}m", self.cfg.replay_secs / 60) };
                    let b = egui::Button::new(RichText::new(format!("Clip {rl}")).strong().color(Color32::from_rgb(20, 8, 44))).fill(ACCENT).corner_radius(CornerRadius::same(16));
                    if ui.add_enabled(running, b).clicked() { eng.save_replay(); }
                    if ui.add_enabled(running, egui::Button::new("Shot").corner_radius(CornerRadius::same(16))).clicked() { eng.screenshot(); }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.add(egui::Button::new("Expand").corner_radius(CornerRadius::same(16))).clicked() { expand = true; }
                    });
                });
            });
            if expand { self.compact = false; set_compact(&ctx, false); }
            if rec_since.is_some() { ctx.request_repaint_after(Duration::from_millis(250)); }
            return;
        }

        // ---------- top bar ----------
        egui::Panel::top("bar").frame(egui::Frame::new().fill(SIDE).stroke(Stroke::new(1.0, LINE)).inner_margin(egui::Margin::symmetric(18, 12))).show(ui, |ui| {
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(Vec2::splat(28.0), egui::Sense::hover());
                ui.painter().circle_filled(r.center(), 14.0, ACCENT);
                ui.painter().circle_filled(r.center(), 6.0, Color32::from_rgb(20, 8, 44));
                ui.label(RichText::new("Lynx").size(20.0).strong());
                ui.add_space(22.0);
                for (t, label) in [(Tab::Capture, "Capture"), (Tab::Library, "Library"), (Tab::Settings, "Settings")] {
                    let sel = self.tab == t;
                    let b = egui::Button::new(RichText::new(label).size(14.0).strong().color(if sel { Color32::from_rgb(20, 8, 44) } else { DIM }))
                        .fill(if sel { ACCENT } else { Color32::TRANSPARENT }).corner_radius(CornerRadius::same(18)).min_size(Vec2::new(86.0, 32.0));
                    if ui.add(b).clicked() { self.tab = t; }
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.add(egui::Button::new(RichText::new("Mini bar").strong()).corner_radius(CornerRadius::same(14))).on_hover_text("Shrink to a small always-on-top bar").clicked() { self.compact = true; set_compact(&ctx, true); }
                    if ui.add(egui::Button::new(RichText::new("Edge dock").strong()).corner_radius(CornerRadius::same(14))).on_hover_text("Slim strip on the screen edge").clicked() { self.dock = true; set_dock(&ctx, true); }
                    let (txt, col) = if let Some(t) = rec_since { (format!("REC  {}", fmt_dur(t.elapsed().as_secs_f64())), RED) }
                        else if running { ("Buffering".to_string(), GREEN) } else { ("Idle".to_string(), DIM) };
                    egui::Frame::new().fill(col.gamma_multiply(0.16)).corner_radius(CornerRadius::same(14)).inner_margin(egui::Margin::symmetric(12, 6)).show(ui, |ui| {
                        ui.label(RichText::new(txt).color(col).strong());
                    });
                    match self.upd.get() {
                        UpdStatus::Ready(path, ver) => {
                            let busy = rec_since.is_some();
                            let b = egui::Button::new(RichText::new(format!("Update to v{ver}")).color(Color32::from_rgb(20, 8, 44)).strong()).fill(GREEN).corner_radius(CornerRadius::same(14));
                            if ui.add_enabled(!busy, b).on_hover_text(if busy { "Finish recording first" } else { "Restarts Lynx and installs the update" }).clicked() {
                                QUITTING.store(true, Ordering::SeqCst);
                                eng.stop_pipeline();
                                if self.upd.install(&path) { std::process::exit(0); } else { QUITTING.store(false, Ordering::SeqCst); eng.toast("Couldn't start the installer"); }
                            }
                        }
                        UpdStatus::Downloading(got, total) => {
                            let f = if total > 0 { got as f32 / total as f32 } else { 0.0 };
                            ui.add(egui::ProgressBar::new(f).desired_width(140.0).text("Updating…"));
                        }
                        _ => {}
                    }
                    if running && !src_label.is_empty() { ui.label(RichText::new(src_label).color(DIM).size(12.0)); }
                });
            });
        });

        egui::CentralPanel::default().frame(egui::Frame::new().fill(BG).inner_margin(egui::Margin::same(16))).show(ui, |ui| {
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                ui.set_width(ui.available_width());

                // messages
                if let Some(e) = &error {
                    egui::Frame::new().fill(RED.gamma_multiply(0.15)).corner_radius(CornerRadius::same(10)).inner_margin(egui::Margin::same(10)).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(RichText::new(e).color(RED).size(12.5));
                    });
                }
                if let Some((t, _)) = &toast { ui.label(RichText::new(t).color(ACCENT).strong()); }
                if jobs > 0 { ui.label(RichText::new("Working…").color(DIM)); }

                match self.tab {
                    Tab::Capture => self.capture_tab(ui, &eng, running, rec_since, rec_bytes),
                    Tab::Library => self.library_tab(ui, &eng, lib_rev),
                    Tab::Settings => self.settings_tab(ui, &eng, &ff, dl),
                }
            });
        });

        // push UI edits back to the engine
        let cur = eng.cfg();
        if self.cfg != cur {
            let hk_changed = self.cfg.hk_record != cur.hk_record || self.cfg.hk_replay != cur.hk_replay || self.cfg.hk_shot != cur.hk_shot;
            eng.set_cfg(self.cfg.clone());
            if hk_changed { self.rebind(); }
            eng.maybe_restart();
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        if self.eng.is_recording() {
            self.eng.stop_record();
            for _ in 0..100 {
                std::thread::sleep(Duration::from_millis(100));
                if self.eng.0.st.lock().unwrap().pending_jobs == 0 { break; }
            }
        }
        self.eng.stop_pipeline();
    }
}

impl App {
    fn capture_tab(&mut self, ui: &mut egui::Ui, eng: &Engine, running: bool, rec_since: Option<Instant>, rec_bytes: u64) {
        // ----- tiles -----
        let recording = rec_since.is_some();
        let rl = if self.cfg.replay_secs < 60 { format!("{}s", self.cfg.replay_secs) } else { format!("{}m", self.cfg.replay_secs / 60) };
        let total_w = ui.available_width();
        let gap = 10.0;
        let (w1, w2) = ((total_w - 2.0 * gap) * 0.5, (total_w - 2.0 * gap) * 0.25);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            let big = |ui: &mut egui::Ui, w: f32, fill: Color32, key: String, title: String, sub: String, fg: Color32, enabled: bool| -> bool {
                let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 120.0), if enabled { egui::Sense::click() } else { egui::Sense::hover() });
                let hov = if enabled && resp.hovered() { 1.0 } else { 0.0 };
                let f = if enabled { fill } else { fill.gamma_multiply(0.35) };
                ui.painter().rect_filled(rect, CornerRadius::same(18), f.lerp_to_gamma(Color32::WHITE, hov * 0.08));
                ui.painter().text(rect.left_top() + Vec2::new(16.0, 14.0), egui::Align2::LEFT_TOP, key, egui::FontId::proportional(12.0), fg.gamma_multiply(0.8));
                ui.painter().text(rect.left_bottom() + Vec2::new(16.0, -56.0), egui::Align2::LEFT_TOP, title, egui::FontId::proportional(21.0), fg);
                ui.painter().text(rect.left_bottom() + Vec2::new(16.0, -14.0), egui::Align2::LEFT_BOTTOM, sub, egui::FontId::proportional(12.0), fg.gamma_multiply(0.75));
                enabled && resp.clicked()
            };
            let (rt, rs) = if let Some(t) = rec_since { (format!("Stop  {}", fmt_dur(t.elapsed().as_secs_f64())), format!("{:.0} MB written", rec_bytes as f64 / 1e6)) } else { (s("Record"), s("Full quality, any program")) };
            if big(ui, w1, RED, self.cfg.hk_record.label(), rt, rs, Color32::WHITE, true) { eng.toggle_record(); }
            if big(ui, w2, ACCENT, self.cfg.hk_replay.label(), format!("Replay {rl}"), s("Save what just happened"), Color32::from_rgb(20, 8, 44), running) { eng.save_replay(); }
            if big(ui, w2, CARD_HI, self.cfg.hk_shot.label(), s("Screenshot"), s("Instant still"), TEXT, running) { eng.screenshot(); }
        });
        let _ = recording;
        ui.add_space(8.0);
        let lib_rev = eng.0.st.lock().unwrap().library_rev;
        if self.clips_rev != lib_rev || self.clips_scan.map(|t| t.elapsed() > Duration::from_secs(8)).unwrap_or(true) { self.scan_clips(lib_rev); }
        if !self.clips.is_empty() {
            ui.label(RichText::new("RECENT CLIPS").size(11.0).color(DIM).strong());
            let n = self.clips.len().min(4);
            let cw = (ui.available_width() - gap * (n as f32 - 1.0)) / n as f32;
            let mut open: Option<PathBuf> = None;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for c in self.clips.iter().take(n) {
                    let (rect, resp) = ui.allocate_exact_size(Vec2::new(cw, 70.0), egui::Sense::click());
                    ui.painter().rect_filled(rect, CornerRadius::same(12), if resp.hovered() { CARD_HI } else { CARD });
                    ui.painter().rect_stroke(rect, CornerRadius::same(12), Stroke::new(1.0, LINE), egui::StrokeKind::Inside);
                    let name = c.path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
                    let name: String = if name.chars().count() > 22 { name.chars().take(21).collect::<String>() + "…" } else { name };
                    ui.painter().text(rect.left_top() + Vec2::new(12.0, 12.0), egui::Align2::LEFT_TOP, name, egui::FontId::proportional(12.5), TEXT);
                    ui.painter().text(rect.left_bottom() + Vec2::new(12.0, -10.0), egui::Align2::LEFT_BOTTOM, format!("{:.0} MB · {}", c.size as f64 / 1e6, ago(c.modified)), egui::FontId::proportional(11.5), DIM);
                    if resp.clicked() { open = Some(c.path.clone()); }
                }
            });
            if let Some(p) = open { open_path(&p); }
            ui.add_space(8.0);
        }

        // ----- source -----
        card(ui, "What to record", |ui| {
            let mut kind = self.cfg.source_kind.clone();
            if chips(ui, &mut kind, &[(s("screen"), "Screen"), (s("window"), "App / game window")]) {
                self.cfg.source_kind = kind;
                if self.cfg.source_kind == "window" { self.refresh_windows(); }
            }
            if self.cfg.source_kind == "screen" {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Monitor").color(DIM));
                    for m in 0..winapi::monitor_count().min(6) { if pill(ui, self.cfg.monitor == m, &format!("{}", m + 1)).clicked() { self.cfg.monitor = m; } }
                });
            } else {
                if self.win_refreshed.map(|t| t.elapsed() > Duration::from_secs(4)).unwrap_or(true) { self.refresh_windows(); }
                let cur = if self.cfg.win_exe.is_empty() { "Choose a window…".to_string() } else { format!("{}", self.cfg.win_exe) };
                ui.horizontal(|ui| {
                    egui::ComboBox::from_id_salt("winpick").width(ui.available_width() - 70.0).selected_text(cur).show_ui(ui, |ui| {
                        for w in self.windows.clone() {
                            if ui.selectable_label(w.exe.eq_ignore_ascii_case(&self.cfg.win_exe) && w.title == self.cfg.win_title, w.label()).clicked() { eng.pick_window(&w); }
                        }
                    });
                    if ui.button("Refresh").on_hover_text("Refresh window list").clicked() { self.refresh_windows(); }
                });
                ui.label(RichText::new("Tip: start your game first, then pick it here. The game can be in borderless or windowed mode.").color(DIM).size(11.5));
            }
        });

        // ----- audio -----
        card(ui, "Audio", |ui| {
            let window = self.cfg.source_kind == "window";
            row_switch(ui, "Game / system sound", &mut self.cfg.audio_system);
            if self.cfg.audio_system {
                ui.add(egui::Slider::new(&mut self.cfg.gain_system, 0.0..=2.0).show_value(false).text("volume"));
                ui.add_enabled_ui(window, |ui| { ui.checkbox(&mut self.cfg.audio_app_only, "Only this app's sound (no Discord, music, etc.)"); });
            }
            row_switch(ui, "Microphone", &mut self.cfg.audio_mic);
            if self.cfg.audio_mic { ui.add(egui::Slider::new(&mut self.cfg.gain_mic, 0.0..=2.0).show_value(false).text("volume")); }
        });

        // ----- replay -----
        card(ui, "Instant replay", |ui| {
            let mut on = self.cfg.buffer_enabled;
            if row_switch(ui, "Always keep the last moments", &mut on) { eng.set_buffer(on); }
            ui.horizontal(|ui| {
                ui.label(RichText::new("Length").color(DIM));
                for (v, l) in [(15u32, "15s"), (30, "30s"), (60, "1m"), (120, "2m"), (300, "5m")] {
                    if pill(ui, self.cfg.replay_secs == v, l).clicked() { self.cfg.replay_secs = v; }
                }
            });
        });
    }

    fn library_tab(&mut self, ui: &mut egui::Ui, eng: &Engine, lib_rev: u64) {
        if self.clips_rev != lib_rev || self.clips_scan.map(|t| t.elapsed() > Duration::from_secs(5)).unwrap_or(true) { self.scan_clips(lib_rev); }
        ui.horizontal(|ui| {
            ui.label(RichText::new("Clips").size(24.0).strong());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("Open folder").clicked() { let _ = std::fs::create_dir_all(&self.cfg.out_dir); open_path(&self.cfg.out_dir); }
                let total: u64 = self.clips.iter().map(|c| c.size).sum();
                ui.label(RichText::new(format!("{} clips · {:.1} GB", self.clips.len(), total as f64 / 1e9)).color(DIM));
            });
        });
        if self.clips.is_empty() {
             ui.add_space(30.0);
            ui.vertical_centered(|ui| { ui.label(RichText::new("No clips yet").size(18.0).strong()); ui.label(RichText::new("Hit Record or save an instant replay and it shows up here.").color(DIM)); }); }

        let mut new_sel: Option<PathBuf> = None;
        for c in &self.clips {
            let name = c.path.file_name().unwrap().to_string_lossy().to_string();
            let selected = self.sel.as_ref() == Some(&c.path);
            let resp = egui::Frame::new().fill(if selected { CARD_HI } else { CARD }).stroke(Stroke::new(1.0, if selected { ACCENT.gamma_multiply(0.6) } else { LINE })).corner_radius(CornerRadius::same(12)).inner_margin(egui::Margin::symmetric(14, 11)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(RichText::new(name).size(13.0));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(RichText::new(format!("{:.0} MB · {}", c.size as f64 / 1e6, ago(c.modified))).color(DIM).size(12.0));
                    });
                });
            }).response.interact(egui::Sense::click());
            if resp.clicked() { new_sel = Some(c.path.clone()); }
        }
        if let Some(p) = new_sel {
            self.sel_dur = eng.probe_duration(&p);
            self.trim = (0.0, self.sel_dur.unwrap_or(0.0));
            self.sel = Some(p);
            self.confirm_delete = None;
        }

        if let Some(p) = self.sel.clone() {
            ui.add_space(6.0);
            card(ui, "Selected clip", |ui| {
                ui.label(RichText::new(p.file_name().unwrap().to_string_lossy().to_string()).strong());
                ui.horizontal_wrapped(|ui| {
                    if ui.button("Play").clicked() { open_path(&p); }
                    if ui.button("Show in folder").clicked() { reveal(&p); }
                    if ui.button("Vertical 9:16").on_hover_text("Center-crop for Shorts / TikTok / Reels").clicked() { eng.vertical(&p); }
                });
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("Shrink for Discord:").color(DIM));
                    for mb in [10u32, 25, 50] { if ui.button(format!("{mb} MB")).clicked() { eng.compress(&p, mb); } }
                });
                if let Some(d) = self.sel_dur {
                    ui.separator();
                    ui.label(RichText::new(format!("Trim (clip length {})", fmt_dur(d))).color(DIM));
                    ui.add(egui::Slider::new(&mut self.trim.0, 0.0..=d).text("start").custom_formatter(|v, _| fmt_dur(v)));
                    ui.add(egui::Slider::new(&mut self.trim.1, 0.0..=d).text("end").custom_formatter(|v, _| fmt_dur(v)));
                    if self.trim.1 <= self.trim.0 + 0.5 { self.trim.1 = (self.trim.0 + 0.5).min(d); }
                    if ui.button("Save trimmed copy").on_hover_text("Fast cut without re-encoding (snaps to the nearest keyframe)").clicked() { eng.trim(&p, self.trim.0, self.trim.1); }
                }
                ui.separator();
                if self.confirm_delete.as_ref() == Some(&p) {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Delete permanently?").color(RED));
                        if ui.button("Yes, delete").clicked() { let _ = std::fs::remove_file(&p); self.sel = None; self.confirm_delete = None; self.clips_scan = None; self.clips_rev = u64::MAX; }
                        if ui.button("Cancel").clicked() { self.confirm_delete = None; }
                    });
                } else if ui.button(RichText::new("Delete").color(RED)).clicked() { self.confirm_delete = Some(p.clone()); }
            });
        }
    }

    fn settings_tab(&mut self, ui: &mut egui::Ui, eng: &Engine, ff: &Option<PathBuf>, dl: Option<(u64, u64)>) {
        ui.label(RichText::new("Settings").size(24.0).strong());
        ui.add_space(4.0);

        card(ui, "Video", |ui| {
            let mut p = self.cfg.preset.clone();
            ui.label(RichText::new("Preset").color(DIM));
            if chips(ui, &mut p, &[(s("performance"), "Performance"), (s("balanced"), "Balanced"), (s("quality"), "Quality")]) { self.cfg.apply_preset(&p); }
            egui::Grid::new("vid").num_columns(2).spacing([14.0, 10.0]).show(ui, |ui| {
                ui.label("Frame rate"); chips(ui, &mut self.cfg.fps, &[(30u32, "30"), (60, "60"), (120, "120")]); ui.end_row();
                ui.label("Resolution"); chips(ui, &mut self.cfg.scale, &[(s("native"), "Native"), (s("1440p"), "1440p"), (s("1080p"), "1080p"), (s("720p"), "720p")]); ui.end_row();
                ui.label("Bitrate"); ui.add(egui::Slider::new(&mut self.cfg.bitrate_mbps, 4..=100).suffix(" Mbps")); ui.end_row();
                ui.label("Codec"); chips(ui, &mut self.cfg.codec, &[(s("h264"), "H.264 (compatible)"), (s("hevc"), "HEVC (smaller)")]); ui.end_row();
                ui.label("Encoder"); chips(ui, &mut self.cfg.encoder, &[(s("auto"), "Auto"), (s("nvenc"), "NVIDIA"), (s("amf"), "AMD"), (s("qsv"), "Intel"), (s("cpu"), "CPU")]); ui.end_row();
                ui.label(""); ui.label(RichText::new(format!("using {}", eng.encoder_summary())).color(DIM).size(12.0)); ui.end_row();
                ui.label("File type"); chips(ui, &mut self.cfg.container, &[(s("mp4"), "MP4"), (s("mkv"), "MKV")]); ui.end_row();
                ui.label("Mouse cursor"); ui.checkbox(&mut self.cfg.cursor, "Show in recordings"); ui.end_row();
                ui.label("Compatibility"); ui.checkbox(&mut self.cfg.compat_capture, "Use Desktop Duplication for screens"); ui.end_row();
            });
            if self.cfg.preset != "custom" {
                let mut probe = self.cfg.clone(); probe.apply_preset(&self.cfg.preset.clone());
                if probe.fps != self.cfg.fps || probe.scale != self.cfg.scale || probe.bitrate_mbps != self.cfg.bitrate_mbps { self.cfg.preset = s("custom"); }
            }
        });

        card(ui, "Hotkeys (work inside games)", |ui| {
            hotkey_row(ui, "Record / stop", &mut self.cfg.hk_record);
            hotkey_row(ui, "Save instant replay", &mut self.cfg.hk_replay);
            hotkey_row(ui, "Screenshot", &mut self.cfg.hk_shot);
            if let Some(e) = &self.hk_err { ui.label(RichText::new(e).color(RED).size(12.0)); }
        });

        card(ui, "Behavior", |ui| {
            row_switch(ui, "Beep when something is saved", &mut self.cfg.sounds);
            row_switch(ui, "Keep running in the tray when closed", &mut self.cfg.tray);
            row_switch(ui, "Start hidden in the tray", &mut self.cfg.start_hidden);
            row_switch(ui, "Auto-capture when a game starts", &mut self.cfg.auto_watch);
            if self.cfg.auto_watch {
                ui.label(RichText::new("Program names, comma separated (e.g. eldenring.exe, valorant.exe)").color(DIM).size(11.5));
                ui.add(egui::TextEdit::singleline(&mut self.cfg.auto_exes).desired_width(f32::INFINITY));
                if ui.button("Add the app I'm using now").clicked() {
                    if let Some(w) = winapi::foreground_window() {
                        if !self.cfg.auto_exes.to_lowercase().contains(&w.exe.to_lowercase()) {
                            if !self.cfg.auto_exes.trim().is_empty() { self.cfg.auto_exes.push_str(", "); }
                            self.cfg.auto_exes.push_str(&w.exe);
                        }
                    } else { eng.toast("Click on the game window first"); }
                }
            }
        });

        card(ui, "Storage", |ui| {
            ui.horizontal(|ui| {
                ui.label("Save to");
                let mut p = self.cfg.out_dir.to_string_lossy().to_string();
                if ui.add(egui::TextEdit::singleline(&mut p).desired_width(ui.available_width() - 70.0)).changed() { self.cfg.out_dir = p.into(); }
                if ui.button("Open").clicked() { let _ = std::fs::create_dir_all(&self.cfg.out_dir); open_path(&self.cfg.out_dir); }
            });
            ui.horizontal(|ui| {
                ui.label("Auto-delete oldest clips above");
                let mut cap = self.cfg.storage_cap_gb;
                ui.add(egui::DragValue::new(&mut cap).range(0..=2000).suffix(" GB"));
                self.cfg.storage_cap_gb = cap;
                ui.label(RichText::new("(0 = never)").color(DIM).size(12.0));
            });
        });

        card(ui, "Updates", |ui| {
            row_switch(ui, "Download updates automatically", &mut self.cfg.auto_update);
            *self.upd.auto.lock().unwrap() = self.cfg.auto_update;
            ui.horizontal(|ui| {
                let txt = match self.upd.get() {
                    UpdStatus::Idle => format!("Version {}", updater::VERSION),
                    UpdStatus::Checking => "Checking for updates…".to_string(),
                    UpdStatus::UpToDate => format!("Version {} – you're up to date", updater::VERSION),
                    UpdStatus::Downloading(..) => "Downloading update…".to_string(),
                    UpdStatus::Ready(_, v) => format!("Version {v} is ready – use the Update button in the sidebar"),
                    UpdStatus::Error(e) => format!("Version {} – update check failed: {e}", updater::VERSION),
                };
                ui.label(RichText::new(txt).color(DIM).size(12.5));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| { if ui.button("Check now").clicked() { self.upd.check_now(); } });
            });
        });

        card(ui, "FFmpeg", |ui| {
            ui.horizontal(|ui| {
                match (ff, dl) {
                    (_, Some((got, total))) => { let f = if total > 0 { got as f32 / total as f32 } else { 0.0 }; ui.add(egui::ProgressBar::new(f).desired_width(220.0).text(format!("{} MB", got / 1_000_000))); }
                    (Some(p), _) => {
                        ui.label(RichText::new(format!("ready  ({})", p.file_name().unwrap().to_string_lossy())).color(GREEN));
                        if ui.button("Update / reinstall").clicked() { eng.download_ffmpeg(); }
                    }
                    (None, _) => { if ui.button("Download FFmpeg (~150 MB)").clicked() { eng.download_ffmpeg(); } }
                }
            });
        });
    }
}

fn main() -> eframe::Result {
    let cfg = Config::load();
    let hidden = cfg.start_hidden && cfg.tray;
    let opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([860.0, 720.0]).with_min_inner_size([680.0, 520.0]).with_title("Lynx").with_visible(!hidden),
        ..Default::default()
    };
    eframe::run_native("Lynx", opts, Box::new(|cc| Ok(Box::new(App::new(cc)))))
}
