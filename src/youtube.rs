use crate::model::*;
use serde_json::Value;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// liveChatId yang sedang tersambung (dipakai untuk mengirim komentar)
pub type ChatIdSlot = Arc<Mutex<Option<String>>>;
use std::time::{Duration, Instant};

const API: &str = "https://www.googleapis.com/youtube/v3";

/// Ambil ID video dari link (youtube.com/live/ID, watch?v=ID, youtu.be/ID, /shorts/ID) atau ID langsung.
pub fn parse_video_id(input: &str) -> String {
    let s = input.trim();
    for marker in ["v=", "/live/", "youtu.be/", "/shorts/"] {
        if let Some(pos) = s.find(marker) {
            let id: String = s[pos + marker.len()..]
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
                .collect();
            if id.len() == 11 {
                return id;
            }
        }
    }
    s.to_string()
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(20)))
        .build()
        .into()
}

fn get_json(agent: &ureq::Agent, url: &str) -> Result<Value, String> {
    let mut resp = agent.get(url).call().map_err(|e| format!("Koneksi gagal: {e}"))?;
    let v: Value = resp.body_mut().read_json().map_err(|e| format!("Respon tidak valid: {e}"))?;
    if let Some(err) = v.get("error") {
        let msg = err["message"].as_str().unwrap_or("error API");
        return Err(msg.to_string());
    }
    Ok(v)
}

/// Tidur sambil cek tombol stop. Return false kalau dihentikan.
fn nap(stop: &AtomicBool, dur: Duration) -> bool {
    let end = Instant::now() + dur;
    while Instant::now() < end {
        if stop.load(Ordering::Relaxed) {
            return false;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    !stop.load(Ordering::Relaxed)
}

pub fn start(hub: Hub, key: String, video: String, slot: ChatIdSlot) -> Arc<AtomicBool> {
    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    std::thread::spawn(move || {
        run(hub, key, video, flag, slot.clone());
        *slot.lock().unwrap() = None;
    });
    stop
}

fn run(hub: Hub, key: String, video: String, stop: Arc<AtomicBool>, slot: ChatIdSlot) {
    let p = Platform::Youtube;
    if key.is_empty() || video.is_empty() {
        hub.status(p, ConnState::Off, "Isi API key dan link live di Pengaturan");
        return;
    }
    let agent = agent();
    let vid = parse_video_id(&video);
    let details_url = format!("{API}/videos?part=liveStreamingDetails&id={vid}&key={key}");

    // 1. Cari liveChatId
    hub.status(p, ConnState::Connecting, "Mencari live chat...");
    let chat_id = loop {
        match get_json(&agent, &details_url) {
            Ok(v) => {
                let d = &v["items"][0]["liveStreamingDetails"];
                if let Some(id) = d["activeLiveChatId"].as_str() {
                    break id.to_string();
                }
                hub.status(p, ConnState::Error, "Live chat belum aktif, coba lagi 15 detik...");
            }
            Err(e) => hub.status(p, ConnState::Error, format!("{e} (coba lagi 15 detik)")),
        }
        if !nap(&stop, Duration::from_secs(15)) {
            return;
        }
    };
    *slot.lock().unwrap() = Some(chat_id.clone());
    hub.status(p, ConnState::Live, format!("Tersambung ke {vid}"));

    // 2. Polling chat
    let mut page_token = String::new();
    let mut first = true;
    let mut last_viewers = Instant::now() - Duration::from_secs(60);

    while !stop.load(Ordering::Relaxed) {
        // Jumlah penonton tiap 30 detik
        if last_viewers.elapsed() >= Duration::from_secs(30) {
            last_viewers = Instant::now();
            if let Ok(v) = get_json(&agent, &details_url) {
                let d = &v["items"][0]["liveStreamingDetails"];
                if let Some(n) = d["concurrentViewers"].as_str().and_then(|s| s.parse().ok()) {
                    hub.viewers(p, n);
                }
            }
        }

        let mut url = format!(
            "{API}/liveChat/messages?liveChatId={chat_id}&part=snippet,authorDetails&maxResults=200&key={key}"
        );
        if !page_token.is_empty() {
            url.push_str(&format!("&pageToken={page_token}"));
        }

        let mut wait = Duration::from_secs(5); // minimal 5 detik supaya kuota API awet
        match get_json(&agent, &url) {
            Ok(v) => {
                if let Some(t) = v["nextPageToken"].as_str() {
                    page_token = t.to_string();
                }
                if let Some(ms) = v["pollingIntervalMillis"].as_u64() {
                    wait = wait.max(Duration::from_millis(ms));
                }
                let items = v["items"].as_array().cloned().unwrap_or_default();
                // Saat baru tersambung, tampilkan 5 pesan terakhir saja
                let skip = if first { items.len().saturating_sub(5) } else { 0 };
                first = false;
                for it in items.iter().skip(skip) {
                    if let Some(msg) = convert(it) {
                        hub.chat(msg);
                    }
                }
                hub.status(p, ConnState::Live, format!("Tersambung ke {vid}"));
            }
            Err(e) => {
                let lower = e.to_lowercase();
                if lower.contains("ended") || lower.contains("not found") || lower.contains("disabled") {
                    hub.status(p, ConnState::Off, "Live chat sudah berakhir");
                    return;
                }
                hub.status(p, ConnState::Error, e);
                wait = Duration::from_secs(15);
            }
        }
        if !nap(&stop, wait) {
            break;
        }
    }
    hub.status(p, ConnState::Off, "Dihentikan");
}

fn convert(it: &Value) -> Option<ChatMsg> {
    let s = &it["snippet"];
    let a = &it["authorDetails"];
    let name = a["displayName"].as_str().unwrap_or("Penonton");
    let text = s["displayMessage"].as_str().unwrap_or("");
    let (kind, text) = match s["type"].as_str()? {
        "textMessageEvent" => (Kind::Chat, text.to_string()),
        "superChatEvent" => (Kind::Donation, text.to_string()),
        "superStickerEvent" => (Kind::Donation, if text.is_empty() { "kirim Super Sticker".into() } else { text.to_string() }),
        "newSponsorEvent" | "memberMilestoneChatEvent" => (Kind::Member, "jadi member".to_string()),
        _ => return None,
    };
    let mut m = ChatMsg::new(Platform::Youtube, kind, name, text);
    m.owner = a["isChatOwner"].as_bool().unwrap_or(false);
    m.moderator = a["isChatModerator"].as_bool().unwrap_or(false);
    m.member = a["isChatSponsor"].as_bool().unwrap_or(false);
    m.amount = s["superChatDetails"]["amountDisplayString"]
        .as_str()
        .or(s["superStickerDetails"]["amountDisplayString"].as_str())
        .map(String::from);
    Some(m)
}
