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



struct Theme { id: &'static str, name: &'static str, bg: [u8; 3], side: [u8; 3], line: [u8; 3], accent: [u8; 3], ink: [u8; 3], red: [u8; 3], text: [u8; 3], dim: [u8; 3], light: bool }
const THEMES: [Theme; 7] = [
    Theme { id: "amber", name: "Amber black", bg: [13, 13, 15], side: [22, 22, 24], line: [38, 38, 42], accent: [255, 176, 32], ink: [42, 26, 0], red: [239, 68, 68], text: [242, 242, 242], dim: [138, 138, 146], light: false },
    Theme { id: "teal", name: "Ocean teal", bg: [10, 18, 22], side: [16, 28, 34], line: [29, 47, 54], accent: [45, 212, 191], ink: [6, 32, 28], red: [244, 63, 94], text: [230, 244, 241], dim: [122, 154, 150], light: false },
    Theme { id: "crimson", name: "Crimson", bg: [20, 10, 12], side: [30, 16, 19], line: [51, 25, 30], accent: [244, 63, 94], ink: [42, 7, 16], red: [251, 146, 60], text: [247, 233, 236], dim: [160, 127, 134], light: false },
    Theme { id: "lime", name: "Forest lime", bg: [11, 19, 13], side: [18, 30, 21], line: [31, 50, 36], accent: [163, 230, 53], ink: [26, 38, 5], red: [248, 113, 113], text: [232, 243, 232], dim: [127, 154, 130], light: false },
    Theme { id: "purple", name: "Violet", bg: [18, 9, 31], side: [30, 20, 50], line: [52, 36, 82], accent: [167, 139, 250], ink: [20, 8, 44], red: [244, 63, 94], text: [235, 235, 240], dim: [150, 140, 175], light: false },
    Theme { id: "sky", name: "Sky light", bg: [238, 243, 248], side: [255, 255, 255], line: [219, 228, 238], accent: [37, 99, 235], ink: [255, 255, 255], red: [239, 68, 68], text: [22, 32, 44], dim: [106, 122, 140], light: true },
    Theme { id: "rose", name: "Rose cream", bg: [247, 241, 236], side: [255, 255, 255], line: [236, 223, 216], accent: [225, 29, 116], ink: [255, 255, 255], red: [220, 38, 38], text: [42, 31, 36], dim: [133, 114, 122], light: true },
];
static THEME_IDX: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
fn th() -> &'static Theme { &THEMES[THEME_IDX.load(Ordering::Relaxed).min(THEMES.len() - 1)] }
fn set_theme(id: &str) { let i = THEMES.iter().position(|t| t.id == id).unwrap_or(0); THEME_IDX.store(i, Ordering::Relaxed); }
fn rgb(c: [u8; 3]) -> Color32 { Color32::from_rgb(c[0], c[1], c[2]) }
fn bg() -> Color32 { rgb(th().bg) }
fn side() -> Color32 { rgb(th().side) }
fn line() -> Color32 { rgb(th().line) }
fn card_bg() -> Color32 { rgb(th().side) }
fn card_hi() -> Color32 { rgb(th().line) }
fn accent() -> Color32 { rgb(th().accent) }
fn ink() -> Color32 { rgb(th().ink) }
fn red() -> Color32 { rgb(th().red) }
fn text() -> Color32 { rgb(th().text) }
fn dim() -> Color32 { rgb(th().dim) }
fn green() -> Color32 { if th().light { Color32::from_rgb(22, 163, 74) } else { Color32::from_rgb(52, 211, 153) } }
fn hover() -> Color32 { rgb(th().line).lerp_to_gamma(rgb(th().text), 0.14) }
fn extreme() -> Color32 { if th().light { Color32::WHITE } else { rgb(th().bg).lerp_to_gamma(Color32::BLACK, 0.35) } }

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
    tab: Option<Tab>,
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
    placed: u8,
    open_prev: Option<Tab>,
    #[cfg(windows)]
    _tray: Option<tray_icon::TrayIcon>,
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let cfg = Config::load();
        set_theme(&cfg.theme);
        style(&cc.egui_ctx);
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
            seen_rev: eng.rev(), eng, hk, hk_err, cfg, tab: None,
            windows: vec![], win_refreshed: None, clips: vec![], clips_rev: u64::MAX, clips_scan: None,
            sel: None, sel_dur: None, trim: (0.0, 0.0), confirm_delete: None, tray_ok,
            upd: Updater::new(cc.egui_ctx.clone(), cfg_auto_update), placed: 0, open_prev: None,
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
    let mut v = if th().light { egui::Visuals::light() } else { egui::Visuals::dark() };
    v.panel_fill = bg();
    v.window_fill = bg();
    v.extreme_bg_color = extreme();
    v.override_text_color = Some(text());
    let r = CornerRadius::same(8);
    for w in [&mut v.widgets.noninteractive, &mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] { w.corner_radius = r; }
    v.widgets.inactive.bg_fill = card_hi();
    v.widgets.inactive.weak_bg_fill = card_hi();
    v.widgets.hovered.bg_fill = hover();
    v.widgets.hovered.weak_bg_fill = hover();
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, line());
    v.widgets.inactive.bg_stroke = Stroke::NONE;
    v.widgets.hovered.bg_stroke = Stroke::new(1.0, accent().gamma_multiply(0.5));
    v.selection.bg_fill = accent().gamma_multiply(0.30);
    v.selection.stroke = Stroke::new(1.0, accent());
    ctx.set_visuals(v);
    ctx.global_style_mut(|s| {
        s.spacing.item_spacing = Vec2::new(8.0, 9.0);
        s.spacing.slider_width = 200.0;
        s.spacing.button_padding = Vec2::new(12.0, 7.0);
    });
}

fn card(ui: &mut egui::Ui, title: &str, add: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new().fill(card_bg()).stroke(Stroke::new(1.0, line())).corner_radius(CornerRadius::same(14)).inner_margin(egui::Margin::same(16)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(Vec2::new(3.0, 12.0), egui::Sense::hover());
            ui.painter().rect_filled(r, CornerRadius::same(2), accent());
            ui.label(RichText::new(title.to_uppercase()).size(11.0).color(dim()).strong());
        });
        ui.add_space(4.0);
        add(ui);
    });
    ui.add_space(6.0);
}

fn pill(ui: &mut egui::Ui, on: bool, label: &str) -> egui::Response {
    let b = egui::Button::new(RichText::new(label).size(13.0).color(if on { ink() } else { text() }).strong())
        .fill(if on { accent() } else { card_hi() }).corner_radius(CornerRadius::same(16)).min_size(Vec2::new(0.0, 28.0));
    ui.add(b)
}

fn switch(ui: &mut egui::Ui, on: &mut bool) -> egui::Response {
    let size = Vec2::new(38.0, 21.0);
    let (rect, mut resp) = ui.allocate_exact_size(size, egui::Sense::click());
    if resp.clicked() { *on = !*on; resp.mark_changed(); }
    let t = ui.ctx().animate_bool_responsive(resp.id, *on);
    let bg = Color32::from_rgb(58, 58, 66).lerp_to_gamma(accent(), t);
    ui.painter().rect_filled(rect, CornerRadius::same(11), bg);
    let x = rect.left() + 10.5 + t * (size.x - 21.0);
    ui.painter().circle_filled(egui::pos2(x, rect.center().y), 7.5, Color32::WHITE);
    resp
}

fn row_switch(ui: &mut egui::Ui, label: &str, on: &mut bool) -> bool {
    let mut ch = false;
    ui.horizontal(|ui| {
        ui.label(RichText::new(label).color(text()));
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

fn layout(ctx: &egui::Context, open: bool) {
    use egui::ViewportCommand as V;
    let ms = ctx.input(|i| i.viewport().monitor_size).unwrap_or(Vec2::new(1920.0, 1080.0));
    let (w, h) = if open { (520.0, (ms.y - 100.0).clamp(420.0, 720.0)) } else { (82.0, 440.0) };
    ctx.send_viewport_cmd(V::InnerSize(Vec2::new(w, h)));
    ctx.send_viewport_cmd(V::OuterPosition(egui::pos2((ms.x - w - 2.0).max(0.0), ((ms.y - h) / 2.0).max(0.0))));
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
        ui.label(RichText::new(label).color(dim()));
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

        if th().id != self.cfg.theme.as_str() { set_theme(&self.cfg.theme); style(&ctx); }

        // ---------- window placement ----------
        let have_ms = ctx.input(|i| i.viewport().monitor_size).is_some();
        if self.placed == 0 || (self.placed == 1 && have_ms) {
            if self.placed == 0 {
                ctx.send_viewport_cmd(egui::ViewportCommand::Decorations(false));
                ctx.send_viewport_cmd(egui::ViewportCommand::WindowLevel(egui::WindowLevel::AlwaysOnTop));
                ctx.send_viewport_cmd(egui::ViewportCommand::MinInnerSize(Vec2::new(70.0, 200.0)));
            }
            layout(&ctx, self.tab.is_some());
            self.placed = if have_ms { 2 } else { 1 };
        }
        if self.open_prev.is_some() != self.tab.is_some() { layout(&ctx, self.tab.is_some()); }
        self.open_prev = self.tab;

        let ink = ink();
        let mut quit = false;

        // ---------- the dock strip ----------
        egui::Panel::right("strip").exact_size(82.0).resizable(false)
            .frame(egui::Frame::new().fill(side()).stroke(Stroke::new(1.0, line())).inner_margin(egui::Margin::symmetric(8, 12))).show(ui, |ui| {
                let drag = ui.interact(ui.max_rect(), egui::Id::new("dock_drag"), egui::Sense::drag());
                if drag.drag_started() { ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag); }
                ui.vertical_centered(|ui| {
                    ui.spacing_mut().item_spacing.y = 8.0;
                    let recording = rec_since.is_some();
                    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(42.0), egui::Sense::click());
                    let hov = if resp.hovered() { 2.0 } else { 0.0 };
                    ui.painter().circle_stroke(rect.center(), 19.0 + hov, Stroke::new(2.0, if recording { red() } else { accent() }));
                    if recording { ui.painter().rect_filled(egui::Rect::from_center_size(rect.center(), Vec2::splat(15.0)), CornerRadius::same(3), red()); }
                    else { ui.painter().circle_filled(rect.center(), 12.0, red()); }
                    if resp.on_hover_text(format!("Record / stop ({})", self.cfg.hk_record.label())).clicked() { eng.toggle_record(); }
                    ui.label(RichText::new(if let Some(t) = rec_since { fmt_dur(t.elapsed().as_secs_f64()) } else if running { s("Buffer") } else { s("Idle") })
                        .size(11.0).strong().color(if recording { red() } else if running { green() } else { dim() }));

                    let rl = if self.cfg.replay_secs < 60 { format!("{}s", self.cfg.replay_secs) } else { format!("{}m", self.cfg.replay_secs / 60) };
                    let b = egui::Button::new(RichText::new(rl).strong().size(12.5).color(ink)).fill(accent()).corner_radius(CornerRadius::same(12)).min_size(Vec2::new(60.0, 34.0));
                    if ui.add_enabled(running, b).on_hover_text(format!("Save instant replay ({})", self.cfg.hk_replay.label())).clicked() { eng.save_replay(); }
                    let b = egui::Button::new(RichText::new("Shot").size(12.5)).corner_radius(CornerRadius::same(12)).min_size(Vec2::new(60.0, 34.0));
                    if ui.add_enabled(running, b).on_hover_text(format!("Screenshot ({})", self.cfg.hk_shot.label())).clicked() { eng.screenshot(); }

                    ui.add_space(6.0);
                    ui.separator();
                    ui.add_space(2.0);
                    for (t, label, tip) in [(Tab::Capture, "Setup", "Source, audio and instant replay"), (Tab::Library, "Clips", "Your recordings"), (Tab::Settings, "More", "Settings")] {
                        let sel = self.tab == Some(t);
                        let b = egui::Button::new(RichText::new(label).size(12.0).strong().color(if sel { ink } else { text() }))
                            .fill(if sel { accent() } else { card_hi() }).corner_radius(CornerRadius::same(12)).min_size(Vec2::new(60.0, 34.0));
                        if ui.add(b).on_hover_text(tip).clicked() { self.tab = if sel { None } else { Some(t) }; }
                    }

                    ui.with_layout(egui::Layout::bottom_up(egui::Align::Center), |ui| {
                        let b = egui::Button::new(RichText::new("Quit").size(11.5).color(red())).fill(Color32::TRANSPARENT).corner_radius(CornerRadius::same(10)).min_size(Vec2::new(60.0, 26.0));
                        if ui.add(b).on_hover_text("Close Lynx").clicked() { quit = true; }
                        match self.upd.get() {
                            UpdStatus::Ready(path, ver) => {
                                let busy = rec_since.is_some();
                                let b = egui::Button::new(RichText::new("Update").color(ink).strong().size(11.5)).fill(green()).corner_radius(CornerRadius::same(10)).min_size(Vec2::new(60.0, 28.0));
                                if ui.add_enabled(!busy, b).on_hover_text(if busy { s("Finish recording first") } else { format!("Install v{ver} and restart") }).clicked() {
                                    QUITTING.store(true, Ordering::SeqCst);
                                    eng.stop_pipeline();
                                    if self.upd.install(&path) { std::process::exit(0); } else { QUITTING.store(false, Ordering::SeqCst); eng.toast("Couldn't start the installer"); }
                                }
                            }
                            UpdStatus::Downloading(got, total) => {
                                let f = if total > 0 { got as f32 / total as f32 } else { 0.0 };
                                ui.add(egui::ProgressBar::new(f).desired_width(60.0));
                            }
                            _ => {}
                        }
                    });
                });
            });

        // ---------- the flyout panel ----------
        if let Some(tab) = self.tab {
            egui::CentralPanel::default().frame(egui::Frame::new().fill(bg()).inner_margin(egui::Margin::same(14))).show(ui, |ui| {
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    if let Some(e) = &error {
                        egui::Frame::new().fill(red().gamma_multiply(0.15)).corner_radius(CornerRadius::same(10)).inner_margin(egui::Margin::same(10)).show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.label(RichText::new(e).color(red()).size(12.5));
                        });
                    }
                    if let Some((t, _)) = &toast { ui.label(RichText::new(t).color(accent()).strong()); }
                    if jobs > 0 { ui.label(RichText::new("Working…").color(dim())); }
                    if running && !src_label.is_empty() { ui.label(RichText::new(format!("Capturing: {src_label}")).color(dim()).size(12.0)); }
                    match tab {
                        Tab::Capture => self.capture_tab(ui, &eng, running, rec_since, rec_bytes),
                        Tab::Library => self.library_tab(ui, &eng, lib_rev),
                        Tab::Settings => self.settings_tab(ui, &eng, &ff, dl),
                    }
                });
            });
        }

        if quit {
            QUITTING.store(true, Ordering::SeqCst);
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }

        // push UI edits back to the engine
        let cur = eng.cfg();
        if eng.rev() != self.seen_rev {
            self.cfg = cur;
            self.seen_rev = eng.rev();
        } else if self.cfg != cur {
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
        // ----- source -----
        card(ui, "What to record", |ui| {
            let mut kind = self.cfg.source_kind.clone();
            if chips(ui, &mut kind, &[(s("screen"), "Screen"), (s("window"), "App / game window")]) {
                self.cfg.source_kind = kind;
                if self.cfg.source_kind == "window" { self.refresh_windows(); }
            }
            if self.cfg.source_kind == "screen" {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Monitor").color(dim()));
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
                ui.label(RichText::new("Tip: start your game first, then pick it here. The game can be in borderless or windowed mode.").color(dim()).size(11.5));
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
                ui.label(RichText::new("Length").color(dim()));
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
                ui.label(RichText::new(format!("{} clips · {:.1} GB", self.clips.len(), total as f64 / 1e9)).color(dim()));
            });
        });
        if self.clips.is_empty() {
             ui.add_space(30.0);
            ui.vertical_centered(|ui| { ui.label(RichText::new("No clips yet").size(18.0).strong()); ui.label(RichText::new("Hit Record or save an instant replay and it shows up here.").color(dim())); }); }

        let mut new_sel: Option<PathBuf> = None;
        for c in &self.clips {
            let name = c.path.file_name().unwrap().to_string_lossy().to_string();
            let selected = self.sel.as_ref() == Some(&c.path);
            let resp = egui::Frame::new().fill(if selected { card_hi() } else { card_bg() }).stroke(Stroke::new(1.0, if selected { accent().gamma_multiply(0.6) } else { line() })).corner_radius(CornerRadius::same(12)).inner_margin(egui::Margin::symmetric(14, 11)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(RichText::new(name).size(13.0));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(RichText::new(format!("{:.0} MB · {}", c.size as f64 / 1e6, ago(c.modified))).color(dim()).size(12.0));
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
                    ui.label(RichText::new("Shrink for Discord:").color(dim()));
                    for mb in [10u32, 25, 50] { if ui.button(format!("{mb} MB")).clicked() { eng.compress(&p, mb); } }
                });
                if let Some(d) = self.sel_dur {
                    ui.separator();
                    ui.label(RichText::new(format!("Trim (clip length {})", fmt_dur(d))).color(dim()));
                    ui.add(egui::Slider::new(&mut self.trim.0, 0.0..=d).text("start").custom_formatter(|v, _| fmt_dur(v)));
                    ui.add(egui::Slider::new(&mut self.trim.1, 0.0..=d).text("end").custom_formatter(|v, _| fmt_dur(v)));
                    if self.trim.1 <= self.trim.0 + 0.5 { self.trim.1 = (self.trim.0 + 0.5).min(d); }
                    if ui.button("Save trimmed copy").on_hover_text("Fast cut without re-encoding (snaps to the nearest keyframe)").clicked() { eng.trim(&p, self.trim.0, self.trim.1); }
                }
                ui.separator();
                if self.confirm_delete.as_ref() == Some(&p) {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Delete permanently?").color(red()));
                        if ui.button("Yes, delete").clicked() { let _ = std::fs::remove_file(&p); self.sel = None; self.confirm_delete = None; self.clips_scan = None; self.clips_rev = u64::MAX; }
                        if ui.button("Cancel").clicked() { self.confirm_delete = None; }
                    });
                } else if ui.button(RichText::new("Delete").color(red())).clicked() { self.confirm_delete = Some(p.clone()); }
            });
        }
    }

    fn settings_tab(&mut self, ui: &mut egui::Ui, eng: &Engine, ff: &Option<PathBuf>, dl: Option<(u64, u64)>) {
        ui.label(RichText::new("Settings").size(24.0).strong());
        ui.add_space(4.0);

        card(ui, "Video", |ui| {
            let mut p = self.cfg.preset.clone();
            ui.label(RichText::new("Preset").color(dim()));
            if chips(ui, &mut p, &[(s("performance"), "Performance"), (s("balanced"), "Balanced"), (s("quality"), "Quality")]) { self.cfg.apply_preset(&p); }
            egui::Grid::new("vid").num_columns(2).spacing([14.0, 10.0]).show(ui, |ui| {
                ui.label("Frame rate"); chips(ui, &mut self.cfg.fps, &[(30u32, "30"), (60, "60"), (120, "120")]); ui.end_row();
                ui.label("Resolution"); chips(ui, &mut self.cfg.scale, &[(s("native"), "Native"), (s("1440p"), "1440p"), (s("1080p"), "1080p"), (s("720p"), "720p")]); ui.end_row();
                ui.label("Bitrate"); ui.add(egui::Slider::new(&mut self.cfg.bitrate_mbps, 4..=100).suffix(" Mbps")); ui.end_row();
                ui.label("Codec"); chips(ui, &mut self.cfg.codec, &[(s("h264"), "H.264 (compatible)"), (s("hevc"), "HEVC (smaller)")]); ui.end_row();
                ui.label("Encoder"); chips(ui, &mut self.cfg.encoder, &[(s("auto"), "Auto"), (s("nvenc"), "NVIDIA"), (s("amf"), "AMD"), (s("qsv"), "Intel"), (s("cpu"), "CPU")]); ui.end_row();
                ui.label(""); ui.label(RichText::new(format!("using {}", eng.encoder_summary())).color(dim()).size(12.0)); ui.end_row();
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
            if let Some(e) = &self.hk_err { ui.label(RichText::new(e).color(red()).size(12.0)); }
        });

        card(ui, "Behavior", |ui| {
            row_switch(ui, "Beep when something is saved", &mut self.cfg.sounds);
            row_switch(ui, "Keep running in the tray when closed", &mut self.cfg.tray);
            row_switch(ui, "Start hidden in the tray", &mut self.cfg.start_hidden);
            row_switch(ui, "Auto-capture when a game starts", &mut self.cfg.auto_watch);
            if self.cfg.auto_watch {
                ui.label(RichText::new("Program names, comma separated (e.g. eldenring.exe, valorant.exe)").color(dim()).size(11.5));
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
                ui.label(RichText::new("(0 = never)").color(dim()).size(12.0));
            });
        });

        card(ui, "Theme", |ui| {
            ui.horizontal_wrapped(|ui| {
                for th_ in THEMES.iter() {
                    let on = self.cfg.theme == th_.id;
                    let (rect, resp) = ui.allocate_exact_size(Vec2::new(104.0, 56.0), egui::Sense::click());
                    ui.painter().rect_filled(rect, CornerRadius::same(10), rgb(th_.bg));
                    ui.painter().rect_stroke(rect, CornerRadius::same(10), Stroke::new(if on { 2.0 } else { 1.0 }, if on { rgb(th_.accent) } else { rgb(th_.line) }), egui::StrokeKind::Inside);
                    ui.painter().circle_filled(rect.left_top() + Vec2::new(16.0, 16.0), 6.0, rgb(th_.accent));
                    ui.painter().rect_filled(egui::Rect::from_min_size(rect.left_top() + Vec2::new(30.0, 12.0), Vec2::new(44.0, 8.0)), CornerRadius::same(4), rgb(th_.line));
                    ui.painter().text(rect.left_bottom() + Vec2::new(10.0, -8.0), egui::Align2::LEFT_BOTTOM, th_.name, egui::FontId::proportional(11.5), rgb(th_.text));
                    if resp.clicked() { self.cfg.theme = th_.id.to_string(); }
                }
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
                ui.label(RichText::new(txt).color(dim()).size(12.5));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| { if ui.button("Check now").clicked() { self.upd.check_now(); } });
            });
        });

        card(ui, "FFmpeg", |ui| {
            ui.horizontal(|ui| {
                match (ff, dl) {
                    (_, Some((got, total))) => { let f = if total > 0 { got as f32 / total as f32 } else { 0.0 }; ui.add(egui::ProgressBar::new(f).desired_width(220.0).text(format!("{} MB", got / 1_000_000))); }
                    (Some(p), _) => {
                        ui.label(RichText::new(format!("ready  ({})", p.file_name().unwrap().to_string_lossy())).color(green()));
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
        viewport: egui::ViewportBuilder::default().with_inner_size([82.0, 440.0]).with_decorations(false).with_always_on_top().with_title("Lynx").with_visible(!hidden),
        ..Default::default()
    };
    eframe::run_native("Lynx", opts, Box::new(|cc| Ok(Box::new(App::new(cc)))))
}
