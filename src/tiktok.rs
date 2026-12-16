//! TikTok lewat helper Node.js kecil (folder `helper/`), karena library TikTok
//! untuk Node jauh lebih stabil. Helper mengirim satu baris JSON per event ke stdout.
use crate::config::app_dir;
use crate::model::*;
use serde_json::Value;
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};

pub type ChildSlot = Arc<Mutex<Option<Child>>>;

fn cmd(program: &str) -> Command {
    // Di Windows, npm dan node dipanggil lewat .cmd / .exe
    #[cfg(windows)]
    let program = if program == "npm" { "npm.cmd" } else { program };
    #[allow(unused_mut)]
    let mut c = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW: jangan munculkan jendela CMD
    }
    c
}

pub fn stop(slot: &ChildSlot) {
    if let Some(mut child) = slot.lock().unwrap().take() {
        let _ = child.kill();
        let _ = child.wait();
    }
}

/// Login TikTok (cookie dari browser) untuk mengirim komentar. Kosong = hanya membaca.
#[derive(Clone, Default)]
pub struct Session {
    pub session_id: String,
    pub target_idc: String,
}

/// Kirim komentar lewat helper yang sedang berjalan.
pub fn send(slot: &ChildSlot, text: &str) -> Result<(), String> {
    let mut guard = slot.lock().unwrap();
    let child = guard.as_mut().ok_or("TikTok belum tersambung")?;
    let stdin = child.stdin.as_mut().ok_or("Helper TikTok tidak siap")?;
    let line = serde_json::json!({ "cmd": "send", "text": text }).to_string();
    writeln!(stdin, "{line}").and_then(|_| stdin.flush()).map_err(|e| format!("Gagal mengirim ke helper: {e}"))
}

pub fn start(hub: Hub, username: String, euler_key: String, session: Session, slot: ChildSlot) {
    stop(&slot);
    std::thread::spawn(move || run(hub, username, euler_key, session, slot));
}

fn run(hub: Hub, username: String, euler_key: String, session: Session, slot: ChildSlot) {
    let p = Platform::Tiktok;
    let username = username.trim().trim_start_matches('@').to_string();
    if username.is_empty() {
        hub.status(p, ConnState::Off, "Isi username TikTok di Pengaturan");
        return;
    }
    let dir = app_dir().join("helper");
    if !dir.join("tiktok-helper.mjs").exists() {
        hub.status(p, ConnState::Error, format!("Folder helper tidak ditemukan di {}", dir.display()));
        return;
    }
    if cmd("node").arg("--version").stdout(Stdio::null()).status().is_err() {
        hub.status(p, ConnState::Error, "Node.js belum terpasang. Download di nodejs.org");
        return;
    }
    if !dir.join("node_modules").exists() {
        hub.status(p, ConnState::Connecting, "Memasang helper TikTok (sekali saja, tunggu ±1 menit)...");
        let ok = cmd("npm")
            .args(["install", "--omit=dev", "--no-audit", "--no-fund"])
            .current_dir(&dir)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if !ok {
            hub.status(p, ConnState::Error, "Gagal npm install di folder helper. Cek koneksi internet.");
            return;
        }
    }

    hub.status(p, ConnState::Connecting, format!("Menyambung ke @{username}..."));
    let mut child = match cmd("node")
        .arg("tiktok-helper.mjs")
        .arg(&username)
        .arg(&euler_key)
        .env("TIKTOK_SESSION_ID", session.session_id.trim())
        .env("TIKTOK_TARGET_IDC", session.target_idc.trim())
        .current_dir(&dir)
        .stdin(Stdio::piped()) // helper ikut berhenti saat aplikasi ditutup
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(c) => c,
        Err(e) => {
            hub.status(p, ConnState::Error, format!("Gagal menjalankan helper: {e}"));
            return;
        }
    };
    let stdout = child.stdout.take().unwrap();
    *slot.lock().unwrap() = Some(child);

    for line in BufReader::new(stdout).lines().map_while(Result::ok) {
        let Ok(v) = serde_json::from_str::<Value>(&line) else { continue };
        handle(&hub, &v);
    }
    // stdout tertutup = helper berhenti (dihentikan atau error)
    if slot.lock().unwrap().take().is_some() {
        hub.status(p, ConnState::Off, "Helper TikTok berhenti");
    }
}

fn handle(hub: &Hub, v: &Value) {
    let p = Platform::Tiktok;
    let s = |k: &str| v[k].as_str().unwrap_or("").to_string();
    match v["t"].as_str().unwrap_or("") {
        "status" => {
            let state = match v["state"].as_str() {
                Some("live") => ConnState::Live,
                Some("connecting") => ConnState::Connecting,
                Some("error") => ConnState::Error,
                _ => ConnState::Off,
            };
            hub.status(p, state, s("info"));
        }
        "viewers" => hub.viewers(p, v["count"].as_u64().unwrap_or(0)),
        "chat" => {
            let mut m = ChatMsg::new(p, Kind::Chat, s("name"), s("text"));
            m.moderator = v["mod"].as_bool().unwrap_or(false);
            m.owner = v["host"].as_bool().unwrap_or(false);
            m.member = v["sub"].as_bool().unwrap_or(false);
            hub.chat(m);
        }
        "gift" => {
            let count = v["count"].as_u64().unwrap_or(1);
            let mut m = ChatMsg::new(p, Kind::Donation, s("name"), format!("kirim {} ×{count}", s("gift")));
            m.amount = Some(format!("🎁 ×{count}"));
            hub.chat(m);
        }
        "follow" => hub.chat(ChatMsg::new(p, Kind::Follow, s("name"), "baru follow! 💙")),
        "sub" => hub.chat(ChatMsg::new(p, Kind::Subscribe, s("name"), "baru subscribe! 🔔")),
        "sent" => hub.event(Event::SendResult(p, Ok(()))),
        "send_error" => hub.event(Event::SendResult(p, Err(s("info")))),
        _ => {}
    }
}
