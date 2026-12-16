// Meowzoo Chat — pembaca chat YouTube + TikTok dalam satu jendela, plus overlay OBS.
#![cfg_attr(windows, windows_subsystem = "windows")] // tanpa jendela CMD di Windows

mod config;
mod float;
mod model;
mod overlay;
mod tiktok;
mod youtube;
mod ytauth;

use config::{app_dir, split_list, Config};
use eframe::egui::{self, Color32, CornerRadius, FontId, Margin, RichText, Stroke, TextFormat};
use model::*;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};

const MAX_MSGS: usize = 3000;

// Warna tema
const BG: Color32 = Color32::from_rgb(0x12, 0x14, 0x1c);
const PANEL: Color32 = Color32::from_rgb(0x1a, 0x1d, 0x28);
const ROW_ALT: Color32 = Color32::from_rgb(0x16, 0x19, 0x23);
const TEXT: Color32 = Color32::from_rgb(0xe8, 0xea, 0xf0);
const MUTED: Color32 = Color32::from_rgb(0x8a, 0x90, 0xa3);
const ACCENT: Color32 = Color32::from_rgb(0xf2, 0xc0, 0x4a);
const YT: Color32 = Color32::from_rgb(0xff, 0x22, 0x44);
const TT: Color32 = Color32::from_rgb(0x25, 0xf4, 0xee);

fn main() -> eframe::Result {
    let cfg = Config::load();
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Meowzoo Chat")
        .with_inner_size([460.0, 720.0])
        .with_min_inner_size([220.0, 160.0])
        .with_transparent(true); // perlu untuk mode chat di atas game
    if cfg.always_on_top {
        viewport = viewport.with_always_on_top();
    }
    let options = eframe::NativeOptions { viewport, ..Default::default() };
    eframe::run_native("Meowzoo Chat", options, Box::new(move |cc| Ok(Box::new(App::new(cc, cfg)))))
}

struct PlatformState {
    state: ConnState,
    info: String,
    viewers: Option<u64>,
}

impl Default for PlatformState {
    fn default() -> Self {
        Self { state: ConnState::Off, info: "Belum tersambung".into(), viewers: None }
    }
}

struct App {
    cfg: Config,
    hub: Hub,
    rx: mpsc::Receiver<Event>,
    msgs: VecDeque<ChatMsg>,
    yt: PlatformState,
    tt: PlatformState,
    yt_stop: Option<Arc<AtomicBool>>,
    tt_child: tiktok::ChildSlot,
    show_settings: bool,
    show_search: bool,
    search: String,
    filter: Option<Platform>,
    logos: [Option<egui::TextureHandle>; 2],
    overlay_status: String,
    // Mode chat di atas game
    float_mode: bool,
    locked: bool,
    lock_time: std::time::Instant,
    normal_size: Option<egui::Vec2>,
    hotkey: Arc<AtomicBool>,
    hwnd: Option<isize>,
    // Kirim komentar
    compose: String,
    focus_compose: bool,
    send_status: Option<(String, bool, std::time::Instant)>,
    yt_chat_id: youtube::ChatIdSlot,
    yt_video: youtube::VideoSlot,
    yt_token: ytauth::TokenCache,
    yt_logging_in: bool,
    bot_only: bool,
    synced_bots: String,
    // Notifikasi
    alert: Option<(ChatMsg, std::time::Instant)>,
    sub_watch: Option<Arc<AtomicBool>>,
    yt_live: Arc<AtomicBool>,
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>, cfg: Config) -> Self {
        setup_style(&cc.egui_ctx);
        let (tx, rx) = mpsc::channel();
        let hub = Hub::new(tx, cc.egui_ctx.clone());

        let overlay_status = match overlay::start(cfg.overlay_port, hub.overlay_clients()) {
            Ok(port) => format!("http://localhost:{port}/"),
            Err(e) => format!("Overlay mati: {e}"),
        };
        let logos = [
            load_logo(&cc.egui_ctx, "youtube"),
            load_logo(&cc.egui_ctx, "tiktok"),
        ];
        let demo = std::env::args().any(|a| a == "--demo");
        if demo {
            start_demo(hub.clone());
        }
        let show_settings = !demo && cfg.youtube_video.trim().is_empty();
        let start_float = std::env::args().any(|a| a == "--float");
        let mut app = Self {
            cfg,
            hub,
            rx,
            msgs: VecDeque::new(),
            yt: PlatformState::default(),
            tt: PlatformState::default(),
            yt_stop: None,
            tt_child: Arc::new(Mutex::new(None)),
            show_settings,
            show_search: false,
            search: String::new(),
            filter: None,
            logos,
            overlay_status,
            float_mode: false,
            locked: false,
            lock_time: std::time::Instant::now(),
            normal_size: None,
            hotkey: float::start_hotkey(cc.egui_ctx.clone()),
            hwnd: window_hwnd(cc),
            compose: String::new(),
            focus_compose: false,
            send_status: None,
            yt_chat_id: Arc::new(Mutex::new(None)),
            yt_video: Arc::new(Mutex::new(None)),
            yt_token: Arc::new(Mutex::new(None)),
            yt_logging_in: false,
            bot_only: false,
            synced_bots: String::new(),
            alert: None,
            sub_watch: None,
            yt_live: Arc::new(AtomicBool::new(false)),
        };
        if start_float {
            app.enter_float(&cc.egui_ctx);
        }
        // Sambung otomatis saat aplikasi dibuka
        if !demo {
            if youtube::parse_handle(&app.cfg.youtube_video).is_some() && !app.cfg.youtube_video.contains("watch?v=") {
                app.connect_youtube();
            }
            if !app.cfg.tiktok_username.trim().is_empty() {
                app.connect_tiktok();
            }
            app.restart_sub_watch();
        }
        app
    }

    fn connect_youtube(&mut self) {
        self.stop_youtube();
        self.cfg.save();
        self.yt_stop = Some(youtube::start(
            self.hub.clone(),
            self.cfg.youtube_api_key.trim().to_string(),
            self.cfg.youtube_video.trim().to_string(),
            self.yt_chat_id.clone(),
            self.yt_video.clone(),
        ));
    }
    fn stop_youtube(&mut self) {
        if let Some(s) = self.yt_stop.take() {
            s.store(true, Ordering::Relaxed);
        }
        self.yt.viewers = None;
    }
    fn connect_tiktok(&mut self) {
        self.cfg.save();
        tiktok::start(
            self.hub.clone(),
            self.cfg.tiktok_username.clone(),
            self.cfg.euler_api_key.trim().to_string(),
            tiktok::Session {
                session_id: self.cfg.tiktok_session_id.clone(),
                target_idc: self.cfg.tiktok_target_idc.clone(),
            },
            self.tt_child.clone(),
        );
    }
    fn stop_tiktok(&mut self) {
        tiktok::stop(&self.tt_child);
        self.tt = PlatformState { info: "Dihentikan".into(), ..Default::default() };
    }

    fn drain_events(&mut self) {
        while let Ok(ev) = self.rx.try_recv() {
            match ev {
                Event::Chat(m) => {
                    if self.hub.is_alert(&m) {
                        self.alert = Some((m.clone(), std::time::Instant::now()));
                        if self.cfg.notify_sound {
                            play_alert_sound();
                        }
                    }
                    self.msgs.push_back(m);
                    if self.msgs.len() > MAX_MSGS {
                        self.msgs.pop_front();
                    }
                }
                Event::Status(p, s, info) => {
                    if p == Platform::Youtube {
                        self.yt_live.store(s == ConnState::Live, Ordering::Relaxed);
                    }
                    let ps = self.ps(p);
                    ps.state = s;
                    ps.info = info;
                    if s == ConnState::Off {
                        ps.viewers = None;
                    }
                }
                Event::Viewers(p, n) => self.ps(p).viewers = Some(n),
                Event::YtLogin(r) => {
                    self.yt_logging_in = false;
                    match r {
                        Ok((refresh, name)) => {
                            self.cfg.youtube_refresh_token = refresh;
                            self.cfg.youtube_account = name.clone();
                            *self.yt_token.lock().unwrap() = None;
                            self.cfg.save();
                            self.set_status(format!("Login Google berhasil: {name}"), true);
                            self.restart_sub_watch();
                        }
                        Err(e) => self.set_status(format!("Login Google gagal: {e}"), false),
                    }
                }
                Event::SendResult(p, r) => match r {
                    Ok(()) => self.set_status(format!("Terkirim ke {} ✓", p.label()), true),
                    Err(e) => self.set_status(format!("{}: {e}", p.label()), false),
                },
                Event::Info(ok, text) => self.set_status(text, ok),
            }
        }
    }

    fn ps(&mut self, p: Platform) -> &mut PlatformState {
        match p {
            Platform::Youtube => &mut self.yt,
            Platform::Tiktok => &mut self.tt,
        }
    }

    fn set_status(&mut self, text: String, ok: bool) {
        self.send_status = Some((text, ok, std::time::Instant::now()));
    }

    /// Samakan daftar nama bot & pilihan overlay ke Hub (dipakai thread lain).
    fn sync_hub(&mut self) {
        if self.synced_bots != self.cfg.bot_names {
            *self.hub.bot_names.write().unwrap() = split_list(&self.cfg.bot_names);
            self.synced_bots = self.cfg.bot_names.clone();
        }
        self.hub.hide_bots_overlay.store(self.cfg.hide_bots_in_overlay, Ordering::Relaxed);
        self.hub.overlay_alerts.store(self.cfg.notify_overlay, Ordering::Relaxed);
        self.hub.tiktok_follow_alerts.store(self.cfg.notify_tt_follow, Ordering::Relaxed);
    }

    /// (Re)start pemantau subscriber YouTube sesuai pengaturan & status login.
    fn restart_sub_watch(&mut self) {
        if let Some(s) = self.sub_watch.take() {
            s.store(true, Ordering::Relaxed);
        }
        if self.cfg.notify_yt_subs && !self.cfg.youtube_refresh_token.is_empty() {
            self.sub_watch = Some(ytauth::watch_subscribers(
                self.hub.clone(),
                self.cfg.youtube_client_id.trim().to_string(),
                self.cfg.youtube_client_secret.trim().to_string(),
                self.cfg.youtube_refresh_token.clone(),
                self.yt_token.clone(),
                self.yt_live.clone(),
            ));
        }
    }

    /// Banner notifikasi besar (subscriber / follow baru), tampil 6 detik.
    pub fn alert_banner(&mut self, ui: &mut egui::Ui) {
        let Some((m, at)) = &self.alert else { return };
        if at.elapsed() > std::time::Duration::from_secs(6) {
            self.alert = None;
            return;
        }
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(250));
        let (title, fill) = match m.kind {
            Kind::Subscribe => ("SUBSCRIBER BARU!", Color32::from_rgb(0xc2, 0x2f, 0x6e)),
            _ => ("FOLLOWER BARU!", Color32::from_rgb(0x15, 0x7a, 0x86)),
        };
        egui::Frame::new()
            .fill(fill)
            .stroke(Stroke::new(2.0, ACCENT))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin::symmetric(12, 8))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    platform_icon(ui, m.platform, self.logo(m.platform), 26.0);
                    ui.vertical(|ui| {
                        ui.label(RichText::new(format!("🔔 {title}")).color(ACCENT).strong().size(13.0));
                        ui.label(RichText::new(format!("{} {}", m.name, m.text)).color(Color32::WHITE).strong().size(17.0));
                    });
                });
            });
        ui.add_space(6.0);
    }

    fn send_comment(&mut self) {
        let text = self.compose.trim().to_string();
        if text.is_empty() {
            return;
        }
        if !self.cfg.send_youtube && !self.cfg.send_tiktok {
            self.set_status("Pilih tujuan dulu: YouTube dan/atau TikTok".into(), false);
            return;
        }
        if self.cfg.send_youtube {
            ytauth::send(
                self.hub.clone(),
                ytauth::SendArgs {
                    client_id: self.cfg.youtube_client_id.trim().to_string(),
                    client_secret: self.cfg.youtube_client_secret.trim().to_string(),
                    refresh_token: self.cfg.youtube_refresh_token.clone(),
                    chat_id: self.yt_chat_id.lock().unwrap().clone(),
                    video_id: self.yt_video.lock().unwrap().clone(),
                    text: text.clone(),
                },
                self.yt_token.clone(),
            );
        }
        if self.cfg.send_tiktok {
            if let Err(e) = tiktok::send(&self.tt_child, &text) {
                self.set_status(format!("TikTok: {e}"), false);
            }
        }
        if self.send_status.as_ref().is_none_or(|s| s.1) {
            self.set_status("Mengirim...".into(), true);
        }
        self.compose.clear();
        self.focus_compose = true;
    }

    fn composer(&mut self, ui: &mut egui::Ui) {
        // Tombol perintah cepat (Nightbot dll)
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            for cmd in split_list(&self.cfg.quick_commands) {
                if ui.small_button(RichText::new(&cmd).color(ACCENT)).on_hover_text("Masukkan ke kolom komentar").clicked() {
                    self.compose = format!("{cmd} ");
                    self.focus_compose = true;
                }
            }
        });
        ui.horizontal(|ui| {
            let yt_on = self.cfg.send_youtube;
            if platform_toggle(ui, Platform::Youtube, yt_on, self.logo(Platform::Youtube)).on_hover_text("Kirim ke chat YouTube").clicked() {
                self.cfg.send_youtube = !yt_on;
            }
            let tt_on = self.cfg.send_tiktok;
            if platform_toggle(ui, Platform::Tiktok, tt_on, self.logo(Platform::Tiktok)).on_hover_text("Kirim ke chat TikTok").clicked() {
                self.cfg.send_tiktok = !tt_on;
            }
            let send_w = 56.0;
            let resp = ui.add(
                egui::TextEdit::singleline(&mut self.compose)
                    .hint_text("Ketik komentar... (Enter untuk kirim)")
                    .desired_width(ui.available_width() - send_w),
            );
            if self.focus_compose {
                resp.request_focus();
                self.focus_compose = false;
            }
            let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if ui.button("Kirim").clicked() || enter {
                self.send_comment();
            }
        });
        if let Some((text, ok, at)) = &self.send_status {
            if at.elapsed() < std::time::Duration::from_secs(8) {
                let c = if *ok { Color32::from_rgb(0x6d, 0xd6, 0x8a) } else { Color32::from_rgb(0xff, 0x6b, 0x7a) };
                ui.label(RichText::new(text).color(c).size(11.5));
                ui.ctx().request_repaint_after(std::time::Duration::from_secs(1));
            }
        }
    }

    fn logo(&self, p: Platform) -> Option<&egui::TextureHandle> {
        self.logos[p as usize].as_ref()
    }

    fn send_test(&self) {
        let mut a = ChatMsg::new(Platform::Youtube, Kind::Chat, "Tes YouTube", "halo kak! !request main Doors");
        a.member = true;
        self.hub.chat(a);
        self.hub.chat(ChatMsg::new(Platform::Tiktok, Kind::Chat, "tes.tiktok", "mabar kapan bang? 🔥"));
        let mut g = ChatMsg::new(Platform::Tiktok, Kind::Donation, "tes.tiktok", "kirim Rose ×5");
        g.amount = Some("🎁 ×5".into());
        self.hub.chat(g);
    }

    // ---------------- UI ----------------

    fn toolbar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label(RichText::new("🐱 Meowzoo Chat").size(16.0).color(TEXT).strong());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if icon_button(ui, "⚙", self.show_settings, "Pengaturan").clicked() {
                    self.show_settings = !self.show_settings;
                }
                ui.add_space(4.0);
                if icon_button(ui, "🗗", false, "Mode chat di atas game (transparan)").clicked() {
                    self.enter_float(ui.ctx());
                }
                if icon_button(ui, "🗑", false, "Bersihkan chat (juga di overlay)").clicked() {
                    self.msgs.clear();
                    self.hub.overlay_send(&serde_json::json!({ "kind": "clear" }));
                }
                if icon_button(ui, "🔍", self.show_search, "Cari chat").clicked() {
                    self.show_search = !self.show_search;
                    if !self.show_search {
                        self.search.clear();
                    }
                }
                if icon_button(ui, "📌", self.cfg.always_on_top, "Selalu di atas jendela lain").clicked() {
                    self.cfg.always_on_top = !self.cfg.always_on_top;
                    let level = if self.cfg.always_on_top {
                        egui::WindowLevel::AlwaysOnTop
                    } else {
                        egui::WindowLevel::Normal
                    };
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::WindowLevel(level));
                    self.cfg.save();
                }
            });
        });
    }

    fn settings(&mut self, ui: &mut egui::Ui) {
        egui::Frame::new()
            .fill(PANEL)
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin::same(12))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                // YouTube
                platform_heading(ui, Platform::Youtube, &self.yt);
                ui.label(RichText::new("@handle channel (otomatis cari live) atau link live").color(MUTED).size(12.0));
                ui.add(egui::TextEdit::singleline(&mut self.cfg.youtube_video).hint_text("@meowzoo01").desired_width(f32::INFINITY));
                ui.label(RichText::new("YouTube Data API key (opsional, cadangan kalau mode tanpa API gagal)").color(MUTED).size(12.0));
                ui.add(egui::TextEdit::singleline(&mut self.cfg.youtube_api_key).password(true).desired_width(f32::INFINITY));
                ui.horizontal(|ui| {
                    if ui.button("Sambungkan").clicked() {
                        self.connect_youtube();
                    }
                    if ui.button("Stop").clicked() {
                        self.stop_youtube();
                        self.yt = PlatformState { info: "Dihentikan".into(), ..Default::default() };
                    }
                });
                ui.add_space(10.0);

                // TikTok
                platform_heading(ui, Platform::Tiktok, &self.tt);
                ui.label(RichText::new("Username TikTok (tanpa @)").color(MUTED).size(12.0));
                ui.add(egui::TextEdit::singleline(&mut self.cfg.tiktok_username).desired_width(f32::INFINITY));
                ui.horizontal(|ui| {
                    if ui.button("Sambungkan").clicked() {
                        self.connect_tiktok();
                    }
                    if ui.button("Stop").clicked() {
                        self.stop_tiktok();
                    }
                });
                ui.add_space(10.0);

                // Kirim komentar
                ui.label(RichText::new("Kirim komentar").color(TEXT).strong().size(15.0));
                ui.label(RichText::new("YouTube — login Google (Client ID & Secret dari Google Cloud, jenis Desktop app)").color(MUTED).size(12.0));
                ui.add(egui::TextEdit::singleline(&mut self.cfg.youtube_client_id).hint_text("Client ID").desired_width(f32::INFINITY));
                ui.add(egui::TextEdit::singleline(&mut self.cfg.youtube_client_secret).hint_text("Client Secret").password(true).desired_width(f32::INFINITY));
                ui.horizontal(|ui| {
                    if self.cfg.youtube_refresh_token.is_empty() {
                        let label = if self.yt_logging_in { "Menunggu login di browser..." } else { "Login Google" };
                        if ui.add_enabled(!self.yt_logging_in, egui::Button::new(label)).clicked() {
                            let id = self.cfg.youtube_client_id.trim().to_string();
                            let secret = self.cfg.youtube_client_secret.trim().to_string();
                            if id.starts_with("GOCSPX-") || secret.ends_with(".apps.googleusercontent.com") {
                                self.set_status("Client ID dan Client Secret tertukar. Client ID berakhiran .apps.googleusercontent.com, Secret diawali GOCSPX-".into(), false);
                            } else if !id.ends_with(".apps.googleusercontent.com") {
                                self.set_status("Client ID harus berakhiran .apps.googleusercontent.com".into(), false);
                            } else {
                                self.cfg.save();
                                self.yt_logging_in = true;
                                ytauth::login(self.hub.clone(), id, secret);
                            }
                        }
                        if self.yt_logging_in && ui.small_button("Batal").clicked() {
                            self.yt_logging_in = false;
                        }
                    } else {
                        ui.label(RichText::new(format!("✅ Login sebagai {}", self.cfg.youtube_account)).color(Color32::from_rgb(0x6d, 0xd6, 0x8a)));
                        if ui.small_button("Logout").clicked() {
                            self.cfg.youtube_refresh_token.clear();
                            if let Some(s) = self.sub_watch.take() {
                                s.store(true, Ordering::Relaxed);
                            }
                            self.cfg.youtube_account.clear();
                            *self.yt_token.lock().unwrap() = None;
                            self.cfg.save();
                        }
                    }
                });
                ui.add_space(6.0);
                ui.label(RichText::new("TikTok — cookie login + Euler Stream API key (berbayar). Rahasiakan sessionid!").color(MUTED).size(12.0));
                ui.add(egui::TextEdit::singleline(&mut self.cfg.tiktok_session_id).hint_text("sessionid").password(true).desired_width(f32::INFINITY));
                ui.add(egui::TextEdit::singleline(&mut self.cfg.tiktok_target_idc).hint_text("tt-target-idc").desired_width(f32::INFINITY));
                ui.add(egui::TextEdit::singleline(&mut self.cfg.euler_api_key).hint_text("Euler Stream API key").password(true).desired_width(f32::INFINITY));
                if ui.button("Terapkan & sambung ulang TikTok").clicked() {
                    self.connect_tiktok();
                }
                ui.add_space(6.0);
                ui.label(RichText::new("Tombol perintah cepat (pisahkan dengan koma)").color(MUTED).size(12.0));
                ui.add(egui::TextEdit::singleline(&mut self.cfg.quick_commands).desired_width(f32::INFINITY));
                ui.add_space(10.0);

                // Bot
                ui.label(RichText::new("Bot (Nightbot dll)").color(TEXT).strong().size(15.0));
                ui.label(RichText::new("Nama akun bot (pisahkan dengan koma)").color(MUTED).size(12.0));
                ui.add(egui::TextEdit::singleline(&mut self.cfg.bot_names).desired_width(f32::INFINITY));
                ui.checkbox(&mut self.cfg.hide_bots_in_overlay, "Sembunyikan pesan bot dari overlay OBS");
                ui.add_space(10.0);
                ui.label(RichText::new("Tampilan").color(TEXT).strong().size(15.0));
                ui.checkbox(&mut self.cfg.colorful_text, "Komentar berwarna (warna berbeda tiap penonton)");
                ui.add_space(10.0);

                // Notifikasi
                ui.label(RichText::new("Notifikasi").color(TEXT).strong().size(15.0));
                let before = self.cfg.notify_yt_subs;
                ui.checkbox(&mut self.cfg.notify_yt_subs, "Subscriber baru YouTube (butuh Login Google di atas)");
                if before != self.cfg.notify_yt_subs {
                    self.restart_sub_watch();
                }
                ui.label(RichText::new("Hemat kuota: dicek tiap 12 detik saat live, tiap 10 menit saat tidak live. Hanya subscriber yang langganannya tidak disembunyikan (publik) yang terdeteksi.").color(MUTED).size(11.0));
                ui.checkbox(&mut self.cfg.notify_tt_follow, "Follower baru TikTok (subscribe TikTok selalu dinotifikasi)");
                ui.checkbox(&mut self.cfg.notify_sound, "Bunyi notifikasi");
                ui.checkbox(&mut self.cfg.notify_overlay, "Tampilkan alert besar di overlay OBS (dilihat penonton)");
                if ui.button("Tes notifikasi").clicked() {
                    self.hub.chat(ChatMsg::new(Platform::Youtube, Kind::Subscribe, "Tes Subscriber", "baru subscribe! 🔔"));
                }
                ui.add_space(10.0);

                // Overlay
                ui.label(RichText::new("Overlay OBS (Browser Source)").color(TEXT).strong());
                ui.horizontal(|ui| {
                    ui.label(RichText::new(&self.overlay_status).color(ACCENT).monospace());
                    if ui.small_button("Salin").clicked() {
                        ui.ctx().copy_text(self.overlay_status.clone());
                    }
                });
                ui.label(RichText::new("Ukuran 1080 × 1920. Opsi: ?side=right  ?max=6  ?fade=20  ?demo=1").color(MUTED).size(11.0));
                ui.horizontal(|ui| {
                    if ui.button("Kirim chat tes").clicked() {
                        self.send_test();
                    }
                    if ui.button("Simpan").clicked() {
                        self.cfg.save();
                    }
                });
            });
        ui.add_space(6.0);
    }

    fn filters(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            for (label, f, bot) in [
                ("Semua", None, false),
                ("YouTube", Some(Platform::Youtube), false),
                ("TikTok", Some(Platform::Tiktok), false),
                ("🤖 Bot", None, true),
            ] {
                let selected = self.filter == f && self.bot_only == bot;
                let text = RichText::new(label).color(if selected { TEXT } else { MUTED });
                if ui.selectable_label(selected, text).clicked() {
                    self.filter = f;
                    self.bot_only = bot;
                }
            }
        });
        if self.show_search {
            ui.add(
                egui::TextEdit::singleline(&mut self.search)
                    .hint_text("Cari nama atau isi chat...")
                    .desired_width(f32::INFINITY),
            );
        }
    }

    fn status_bar(&self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            for (p, s) in [(Platform::Youtube, &self.yt), (Platform::Tiktok, &self.tt)] {
                let (dot, _) = state_color(s.state);
                ui.label(RichText::new("●").color(dot).size(11.0)).on_hover_text(&s.info);
                platform_icon(ui, p, self.logo(p), 14.0);
                let n = s.viewers.map(format_thousands).unwrap_or_else(|| "–".into());
                ui.label(RichText::new(n).color(MUTED)).on_hover_text(format!("{}: {}", p.label(), s.info));
                ui.add_space(10.0);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(RichText::new(format!("{} pesan", self.msgs.len())).color(MUTED).size(11.0));
                ui.add_space(8.0);
                // Alamat overlay OBS selalu terlihat; klik untuk menyalin
                let url = self.overlay_status.clone();
                let link = ui
                    .add(egui::Label::new(RichText::new(format!("OBS: {url}")).color(ACCENT).size(11.0)).sense(egui::Sense::click()))
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text("Klik untuk menyalin alamat overlay OBS (Browser Source)");
                if link.clicked() {
                    ui.ctx().copy_text(url);
                }
            });
        });
    }

    fn chat_list(&self, ui: &mut egui::Ui) {
        let q = self.search.to_lowercase();
        let rows: Vec<&ChatMsg> = self
            .msgs
            .iter()
            .filter(|m| self.filter.is_none_or(|f| m.platform == f))
            .filter(|m| !self.bot_only || m.bot)
            .filter(|m| q.is_empty() || m.name.to_lowercase().contains(&q) || m.text.to_lowercase().contains(&q))
            .collect();

        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .stick_to_bottom(true)
            .show(ui, |ui| {
                if rows.is_empty() {
                    ui.add_space(30.0);
                    ui.vertical_centered(|ui| {
                        ui.label(RichText::new("Belum ada chat").color(MUTED));
                        ui.label(RichText::new("Buka ⚙ Pengaturan untuk menyambungkan YouTube & TikTok").color(MUTED).size(11.0));
                    });
                }
                for (i, m) in rows.iter().enumerate() {
                    self.chat_row(ui, m, i);
                }
            });
    }

    fn chat_row(&self, ui: &mut egui::Ui, m: &ChatMsg, i: usize) {
        let (fill, bar) = if m.bot {
            (Color32::from_rgb(0x1c, 0x1a, 0x2a), Some(Color32::from_rgb(0x9a, 0x7c, 0xff)))
        } else {
            match m.kind {
            Kind::Donation => (Color32::from_rgb(0x3a, 0x2f, 0x12), Some(ACCENT)),
            Kind::Member => (Color32::from_rgb(0x15, 0x33, 0x22), Some(Color32::from_rgb(0x4c, 0xd9, 0x7b))),
            Kind::Follow => (Color32::from_rgb(0x14, 0x2c, 0x36), Some(TT)),
            Kind::Subscribe => (Color32::from_rgb(0x3d, 0x16, 0x2c), Some(Color32::from_rgb(0xff, 0x6f, 0xb5))),
            Kind::Chat if m.owner || m.moderator => (Color32::from_rgb(0x16, 0x22, 0x44), Some(Color32::from_rgb(0x4d, 0x8d, 0xff))),
            Kind::Chat => (if i % 2 == 0 { BG } else { ROW_ALT }, None),
            }
        };
        let resp = egui::Frame::new()
            .fill(fill)
            .inner_margin(Margin { left: 10, right: 8, top: 5, bottom: 5 })
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(RichText::new(&m.time).color(MUTED).size(12.0).monospace());
                    avatar(ui, m, self.logo(m.platform));
                    ui.add_space(2.0);

                    let mut job = egui::text::LayoutJob::default();
                    let body = FontId::proportional(14.0);
                    let name_color = if m.owner { ACCENT } else { name_color(&m.name) };
                    job.append(&m.name, 0.0, TextFormat::simple(FontId::proportional(14.5), name_color));
                    let badge = if m.bot {
                        " 🤖"
                    } else if m.owner {
                        " 🎮"
                    } else if m.moderator {
                        " 🔧"
                    } else if m.member {
                        " ◆"
                    } else {
                        ""
                    };
                    if !badge.is_empty() {
                        job.append(badge, 0.0, TextFormat::simple(FontId::proportional(12.0), Color32::from_rgb(0x6d, 0xd6, 0x8a)));
                    }
                    let sep = if m.kind == Kind::Chat || m.kind == Kind::Donation && m.platform == Platform::Youtube { ":  " } else { "  " };
                    job.append(sep, 0.0, TextFormat::simple(body.clone(), MUTED));
                    if let (Some(a), Platform::Youtube) = (&m.amount, m.platform) {
                        job.append(&format!("[{a}] "), 0.0, TextFormat::simple(body.clone(), ACCENT));
                    }
                    let text_color = match m.kind {
                        _ if m.bot => Color32::from_rgb(0xb8, 0xb0, 0xd8),
                        Kind::Chat if self.cfg.colorful_text => text_tint(&m.name),
                        Kind::Chat => TEXT,
                        _ => Color32::from_rgb(0xd8, 0xdc, 0xe6),
                    };
                    job.append(&m.text, 0.0, TextFormat::simple(body, text_color));
                    job.wrap.max_width = ui.available_width();
                    ui.add(egui::Label::new(job).wrap());
                });
            });
        if let Some(c) = bar {
            let r = resp.response.rect;
            ui.painter().rect_filled(egui::Rect::from_min_size(r.min, egui::vec2(3.0, r.height())), 0.0, c);
        }
    }
}

impl eframe::App for App {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0, 0.0, 0.0, 0.0] // latar transparan; mode biasa menggambar latarnya sendiri
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.drain_events();
        self.sync_hub();
        if self.float_mode {
            self.float_ui(ui);
            return;
        }

        egui::Panel::top("toolbar")
            .frame(egui::Frame::new().fill(PANEL).inner_margin(Margin::symmetric(10, 8)))
            .show(ui, |ui| self.toolbar(ui));

        egui::Panel::bottom("status")
            .frame(egui::Frame::new().fill(PANEL).inner_margin(Margin::symmetric(10, 6)))
            .show(ui, |ui| self.status_bar(ui));

        egui::Panel::bottom("composer")
            .frame(egui::Frame::new().fill(Color32::from_rgb(0x16, 0x19, 0x23)).inner_margin(Margin::symmetric(8, 6)))
            .show(ui, |ui| self.composer(ui));

        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(BG).inner_margin(Margin::symmetric(8, 6)))
            .show(ui, |ui| {
                self.alert_banner(ui);
                if self.show_settings {
                    egui::ScrollArea::vertical()
                        .id_salt("settings")
                        .max_height(ui.available_height() * 0.65)
                        .show(ui, |ui| self.settings(ui));
                }
                self.filters(ui);
                ui.add_space(4.0);
                self.chat_list(ui);
            });
    }
}

impl Drop for App {
    fn drop(&mut self) {
        if let Some(s) = &self.sub_watch {
            s.store(true, Ordering::Relaxed);
        }
        tiktok::stop(&self.tt_child);
        if let Some(s) = &self.yt_stop {
            s.store(true, Ordering::Relaxed);
        }
        self.cfg.save();
    }
}

// ---------------- Komponen kecil ----------------

fn icon_button(ui: &mut egui::Ui, icon: &str, active: bool, tip: &str) -> egui::Response {
    let color = if active { ACCENT } else { MUTED };
    ui.add(egui::Button::new(RichText::new(icon).size(16.0).color(color)).frame(false))
        .on_hover_text(tip)
}

fn state_color(s: ConnState) -> (Color32, &'static str) {
    match s {
        ConnState::Live => (Color32::from_rgb(0x3d, 0xd6, 0x6f), "live"),
        ConnState::Connecting => (Color32::from_rgb(0xf2, 0xb5, 0x2e), "menyambung"),
        ConnState::Error => (Color32::from_rgb(0xff, 0x55, 0x66), "error"),
        ConnState::Off => (MUTED, "off"),
    }
}

fn platform_heading(ui: &mut egui::Ui, p: Platform, s: &PlatformState) {
    let (c, label) = state_color(s.state);
    ui.horizontal(|ui| {
        ui.label(RichText::new(p.label()).color(TEXT).strong().size(15.0));
        ui.label(RichText::new(format!("● {label}")).color(c).size(12.0));
    });
    ui.label(RichText::new(&s.info).color(MUTED).size(11.0));
}

fn platform_color(p: Platform) -> Color32 {
    match p {
        Platform::Youtube => YT,
        Platform::Tiktok => TT,
    }
}

/// Logo platform: pakai file logos/youtube.png & logos/tiktok.png kalau ada,
/// kalau tidak ada pakai lingkaran berwarna berisi huruf.
fn platform_icon(ui: &mut egui::Ui, p: Platform, logo: Option<&egui::TextureHandle>, size: f32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover());
    paint_platform_icon(ui, rect, p, logo);
}

fn paint_platform_icon(ui: &egui::Ui, rect: egui::Rect, p: Platform, logo: Option<&egui::TextureHandle>) {
    let painter = ui.painter();
    if let Some(tex) = logo {
        let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
        painter.circle_filled(rect.center(), rect.width() * 0.55, Color32::WHITE);
        painter.image(tex.id(), rect.shrink(rect.width() * 0.12), uv, Color32::WHITE);
    } else {
        let c = platform_color(p);
        painter.circle_filled(rect.center(), rect.width() / 2.0, c);
        let letter = if p == Platform::Youtube { "Y" } else { "T" };
        let fg = if p == Platform::Youtube { Color32::WHITE } else { Color32::BLACK };
        painter.text(rect.center(), egui::Align2::CENTER_CENTER, letter, FontId::proportional(rect.width() * 0.62), fg);
    }
}

fn avatar(ui: &mut egui::Ui, m: &ChatMsg, logo: Option<&egui::TextureHandle>) {
    let size = 24.0;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(size + 4.0, size + 2.0), egui::Sense::hover());
    let center = egui::pos2(rect.left() + size / 2.0, rect.top() + size / 2.0);
    let painter = ui.painter();
    painter.circle_filled(center, size / 2.0, name_color(&m.name).gamma_multiply(0.55));
    let initial: String = m.name.chars().find(|c| c.is_alphanumeric()).unwrap_or('?').to_uppercase().collect();
    painter.text(center, egui::Align2::CENTER_CENTER, initial, FontId::proportional(12.0), Color32::WHITE);
    let badge = egui::Rect::from_center_size(center + egui::vec2(9.0, 8.0), egui::vec2(12.0, 12.0));
    painter.circle_stroke(badge.center(), 7.0, Stroke::new(2.0, BG));
    paint_platform_icon(ui, badge, m.platform, logo);
}

/// Tombol pilih tujuan kirim: logo platform (kalau ada file logo) atau huruf Y / T.
fn platform_toggle(ui: &mut egui::Ui, p: Platform, on: bool, logo: Option<&egui::TextureHandle>) -> egui::Response {
    let resp = ui.add(egui::Button::new("    ").selected(on).min_size(egui::vec2(30.0, 22.0)));
    let icon = egui::Rect::from_center_size(resp.rect.center(), egui::vec2(16.0, 16.0));
    paint_platform_icon(ui, icon, p, logo);
    if !on {
        // redupkan kalau tidak dipilih
        ui.painter().rect_filled(icon.expand(2.0), 4.0, Color32::from_black_alpha(150));
    }
    resp
}

/// Warna isi komentar: versi lebih terang dari warna nama penonton.
pub fn text_tint(name: &str) -> Color32 {
    let c = name_color(name);
    let mix = |v: u8| v + ((255 - v) as f32 * 0.55) as u8;
    Color32::from_rgb(mix(c.r()), mix(c.g()), mix(c.b()))
}

/// Warna nama tetap untuk tiap username (seperti chat Twitch/YouTube).
fn name_color(name: &str) -> Color32 {
    const PALETTE: [Color32; 8] = [
        Color32::from_rgb(0x5b, 0xa8, 0xff),
        Color32::from_rgb(0xff, 0x7a, 0x9c),
        Color32::from_rgb(0x6d, 0xd6, 0x8a),
        Color32::from_rgb(0xf2, 0xa5, 0x4a),
        Color32::from_rgb(0xb3, 0x8c, 0xff),
        Color32::from_rgb(0x4e, 0xd8, 0xd0),
        Color32::from_rgb(0xf2, 0xd0, 0x4a),
        Color32::from_rgb(0xff, 0x8f, 0x6b),
    ];
    let h = name.bytes().fold(5381u32, |h, b| h.wrapping_mul(33) ^ b as u32);
    PALETTE[(h % PALETTE.len() as u32) as usize]
}

/// Bunyi notifikasi singkat (Windows).
fn play_alert_sound() {
    #[cfg(windows)]
    {
        #[link(name = "user32")]
        unsafe extern "system" {
            fn MessageBeep(kind: u32) -> i32;
        }
        unsafe {
            MessageBeep(0x40); // MB_ICONASTERISK
        }
    }
}

/// Mode demo (`meowzoo-chat.exe --demo`): chat palsu untuk mencoba tampilan.
fn start_demo(hub: Hub) {
    std::thread::spawn(move || {
        let yt = ["KanalNgopi", "fajar.dk", "Putri Ayu", "Yoga P", "RobloxKing99"];
        let tt = ["anggi.r", "intan.mp4", "kucingoren.id", "zeta.valo"];
        let lines = ["mantap kontennya", "wkwkwk", "kakak keren banget", "mabar kapan bang", "first time nonton!", "!request main Doors", "GG kak 🔥", "dari Bandung hadir 👋"];
        hub.status(Platform::Youtube, ConnState::Live, "Mode demo");
        hub.status(Platform::Tiktok, ConnState::Live, "Mode demo");
        let mut i: usize = 0;
        loop {
            i += 1;
            let r = (i * 7919) % 100;
            let tiktok = i % 2 == 0;
            let p = if tiktok { Platform::Tiktok } else { Platform::Youtube };
            let name = if tiktok { tt[i % tt.len()] } else { yt[i % yt.len()] };
            let mut m = ChatMsg::new(p, Kind::Chat, name, lines[(i * 3) % lines.len()]);
            if r < 8 {
                m.kind = if tiktok { Kind::Donation } else { Kind::Member };
                m.text = if tiktok { "kirim Rose ×5".into() } else { "jadi member".into() };
                if tiktok {
                    m.amount = Some("🎁 ×5".into());
                }
            } else if r < 12 && !tiktok {
                m.kind = Kind::Donation;
                m.amount = Some("Rp20.000".into());
            } else if r < 18 {
                m.moderator = true;
            } else if r < 30 {
                m.member = true;
            }
            if i % 17 == 0 {
                hub.chat(ChatMsg::new(Platform::Youtube, Kind::Subscribe, "RobloxKing99", "baru subscribe! 🔔"));
            }
            if i % 9 == 0 {
                m = ChatMsg::new(Platform::Youtube, Kind::Chat, "Nightbot", "Mau mabar atau request game? Ketik !request nama_game 🎮");
                m.moderator = true;
            }
            hub.chat(m);
            hub.viewers(Platform::Youtube, 1200 + (i as u64 * 13) % 150);
            hub.viewers(Platform::Tiktok, 330 + (i as u64 * 7) % 40);
            std::thread::sleep(std::time::Duration::from_millis(900));
        }
    });
}

/// HWND jendela utama (khusus Windows), dipakai untuk menyembunyikan chat dari OBS.
fn window_hwnd(cc: &eframe::CreationContext<'_>) -> Option<isize> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match cc.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(w) => Some(w.hwnd.get()),
        _ => None,
    }
}

fn format_thousands(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push('.');
        }
        out.push(c);
    }
    out
}

fn load_logo(ctx: &egui::Context, name: &str) -> Option<egui::TextureHandle> {
    let bytes = std::fs::read(app_dir().join("logos").join(format!("{name}.png"))).ok()?;
    let img = image::load_from_memory(&bytes).ok()?.to_rgba8();
    let size = [img.width() as usize, img.height() as usize];
    let color = egui::ColorImage::from_rgba_unmultiplied(size, img.as_raw());
    Some(ctx.load_texture(name, color, egui::TextureOptions::LINEAR))
}

fn setup_style(ctx: &egui::Context) {
    // Di Windows pakai font Segoe UI supaya lebih rapi
    #[cfg(windows)]
    {
        let mut fonts = egui::FontDefinitions::default();
        if let Ok(bytes) = std::fs::read("C:\\Windows\\Fonts\\segoeui.ttf") {
            fonts.font_data.insert("segoe".into(), Arc::new(egui::FontData::from_owned(bytes)));
            fonts.families.entry(egui::FontFamily::Proportional).or_default().insert(0, "segoe".into());
            ctx.set_fonts(fonts);
        }
    }
    let mut visuals = egui::Visuals::dark();
    visuals.panel_fill = BG;
    visuals.window_fill = PANEL;
    visuals.extreme_bg_color = Color32::from_rgb(0x0e, 0x10, 0x16);
    visuals.selection.bg_fill = Color32::from_rgb(0x2a, 0x3a, 0x66);
    visuals.override_text_color = None;
    ctx.set_visuals(visuals);
}
