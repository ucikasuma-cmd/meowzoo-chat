use serde::{Deserialize, Serialize};
use std::io::Write;
use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc::Sender, Arc, Mutex, RwLock};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Platform {
    Youtube,
    Tiktok,
}

impl Platform {
    pub fn label(self) -> &'static str {
        match self {
            Platform::Youtube => "YouTube",
            Platform::Tiktok => "TikTok",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Chat,
    Donation, // Super Chat / Super Sticker / Gift
    Member,   // member baru
    Follow,
    /// subscriber baru (YouTube) / subscribe (TikTok)
    Subscribe,
}

#[derive(Clone, Debug, Serialize)]
pub struct ChatMsg {
    pub platform: Platform,
    pub kind: Kind,
    pub time: String,
    pub name: String,
    pub text: String,
    pub amount: Option<String>,
    pub owner: bool,
    pub moderator: bool,
    pub member: bool,
    pub bot: bool,
}

impl ChatMsg {
    pub fn new(platform: Platform, kind: Kind, name: impl Into<String>, text: impl Into<String>) -> Self {
        Self {
            platform,
            kind,
            time: chrono::Local::now().format("%H:%M").to_string(),
            name: name.into(),
            text: text.into(),
            amount: None,
            owner: false,
            moderator: false,
            member: false,
            bot: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConnState {
    Off,
    Connecting,
    Live,
    Error,
}

pub enum Event {
    Chat(ChatMsg),
    Status(Platform, ConnState, String),
    Viewers(Platform, u64),
    /// Hasil login Google: (refresh_token, nama channel)
    YtLogin(Result<(String, String), String>),
    /// Hasil mengirim komentar
    SendResult(Platform, Result<(), String>),
    /// Pesan info singkat untuk ditampilkan di aplikasi (ok?, teks)
    Info(bool, String),
}

/// Menyalurkan event ke UI dan ke overlay OBS sekaligus.
#[derive(Clone)]
pub struct Hub {
    tx: Sender<Event>,
    ctx: eframe::egui::Context,
    overlay_clients: Arc<Mutex<Vec<TcpStream>>>,
    pub bot_names: Arc<RwLock<Vec<String>>>,
    pub hide_bots_overlay: Arc<AtomicBool>,
    /// tampilkan alert besar di overlay OBS untuk subscriber/follow
    pub overlay_alerts: Arc<AtomicBool>,
    /// follow TikTok ikut dijadikan alert
    pub tiktok_follow_alerts: Arc<AtomicBool>,
}

impl Hub {
    pub fn new(tx: Sender<Event>, ctx: eframe::egui::Context) -> Self {
        Self {
            tx,
            ctx,
            overlay_clients: Arc::new(Mutex::new(Vec::new())),
            bot_names: Arc::new(RwLock::new(Vec::new())),
            hide_bots_overlay: Arc::new(AtomicBool::new(true)),
            overlay_alerts: Arc::new(AtomicBool::new(true)),
            tiktok_follow_alerts: Arc::new(AtomicBool::new(true)),
        }
    }

    pub fn overlay_clients(&self) -> Arc<Mutex<Vec<TcpStream>>> {
        self.overlay_clients.clone()
    }

    pub fn chat(&self, mut msg: ChatMsg) {
        let lower = msg.name.to_lowercase();
        msg.bot = msg.bot || self.bot_names.read().unwrap().iter().any(|b| !b.is_empty() && lower == b.to_lowercase());
        if !(msg.bot && self.hide_bots_overlay.load(Ordering::Relaxed)) {
            self.overlay_send(&serde_json::json!({ "kind": "chat", "msg": msg }));
        }
        if self.is_alert(&msg) && self.overlay_alerts.load(Ordering::Relaxed) {
            self.overlay_send(&serde_json::json!({ "kind": "alert", "msg": msg }));
        }
        let _ = self.tx.send(Event::Chat(msg));
        self.ctx.request_repaint();
    }

    pub fn status(&self, p: Platform, s: ConnState, info: impl Into<String>) {
        let _ = self.tx.send(Event::Status(p, s, info.into()));
        self.ctx.request_repaint();
    }

    /// Apakah pesan ini perlu notifikasi (subscriber baru / follow TikTok)?
    pub fn is_alert(&self, m: &ChatMsg) -> bool {
        match m.kind {
            Kind::Subscribe => true,
            Kind::Follow => self.tiktok_follow_alerts.load(Ordering::Relaxed),
            _ => false,
        }
    }

    pub fn event(&self, ev: Event) {
        let _ = self.tx.send(ev);
        self.ctx.request_repaint();
    }

    pub fn viewers(&self, p: Platform, n: u64) {
        let _ = self.tx.send(Event::Viewers(p, n));
        self.ctx.request_repaint();
    }

    pub fn overlay_send(&self, v: &serde_json::Value) {
        let line = format!("data: {}\n\n", v);
        let mut clients = self.overlay_clients.lock().unwrap();
        clients.retain_mut(|c| c.write_all(line.as_bytes()).and_then(|_| c.flush()).is_ok());
    }
}
