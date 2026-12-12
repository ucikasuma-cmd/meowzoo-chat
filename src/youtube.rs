//! Membaca chat live YouTube.
//!
//! Cara utama: langsung dari halaman chat YouTube (tanpa API, tanpa kuota).
//! Cadangan: YouTube Data API (pakai API key, kuota 10.000/hari).
//!
//! Input boleh berupa link live, ID video, atau handle channel (@meowzoo01).
//! Kalau handle, aplikasi otomatis mencari live yang sedang berjalan dan
//! menyambung lagi sendiri setiap kali kamu mulai live baru.
use crate::model::*;
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// liveChatId (mode API) yang sedang tersambung
pub type ChatIdSlot = Arc<Mutex<Option<String>>>;
/// ID video live yang sedang tersambung (dipakai untuk mengirim komentar)
pub type VideoSlot = Arc<Mutex<Option<String>>>;

const API: &str = "https://www.googleapis.com/youtube/v3";
const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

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

/// "@meowzoo01" atau "youtube.com/@meowzoo01" → Some("@meowzoo01")
pub fn parse_handle(input: &str) -> Option<String> {
    let s = input.trim();
    let start = s.find('@')?;
    let handle: String = s[start..]
        .chars()
        .take_while(|c| *c == '@' || c.is_alphanumeric() || matches!(c, '.' | '_' | '-'))
        .collect();
    (handle.len() > 1).then_some(handle)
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

fn get_page(agent: &ureq::Agent, url: &str) -> Result<String, String> {
    let mut resp = agent
        .get(url)
        .header("User-Agent", UA)
        .header("Accept-Language", "id-ID,id;q=0.9,en;q=0.8")
        .header("Cookie", "CONSENT=YES+1; SOCS=CAI")
        .call()
        .map_err(|e| format!("Koneksi gagal: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("YouTube membalas {}", resp.status()));
    }
    resp.body_mut()
        .with_config()
        .limit(40 * 1024 * 1024)
        .read_to_string()
        .map_err(|e| format!("Gagal membaca halaman: {e}"))
}

fn post_json(agent: &ureq::Agent, url: &str, body: &Value) -> Result<String, String> {
    let mut resp = agent
        .post(url)
        .header("User-Agent", UA)
        .header("Accept-Language", "id-ID,id;q=0.9,en;q=0.8")
        .header("Origin", "https://www.youtube.com")
        .send_json(body)
        .map_err(|e| format!("Koneksi gagal: {e}"))?;
    let status = resp.status();
    let text = resp
        .body_mut()
        .with_config()
        .limit(40 * 1024 * 1024)
        .read_to_string()
        .map_err(|e| format!("Gagal membaca respon: {e}"))?;
    if !status.is_success() {
        return Err(format!("YouTube membalas {status}"));
    }
    Ok(text)
}

/// Cari nilai string pertama untuk `"key":"..."` di teks mentah.
fn find_str(hay: &str, key: &str) -> Option<String> {
    let pat = format!("\"{key}\":\"");
    let start = hay.find(&pat)? + pat.len();
    let mut out = String::new();
    let mut esc = false;
    for c in hay[start..].chars() {
        if esc {
            out.push(c);
            esc = false;
        } else if c == '\\' {
            esc = true;
        } else if c == '"' {
            return Some(out);
        } else {
            out.push(c);
        }
    }
    None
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

pub fn start(hub: Hub, key: String, input: String, chat_slot: ChatIdSlot, video_slot: VideoSlot) -> Arc<AtomicBool> {
    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    std::thread::spawn(move || {
        run(&hub, &key, &input, &flag, &chat_slot, &video_slot);
        *chat_slot.lock().unwrap() = None;
        *video_slot.lock().unwrap() = None;
        if flag.load(Ordering::Relaxed) {
            hub.status(Platform::Youtube, ConnState::Off, "Dihentikan");
        }
    });
    stop
}

enum End {
    /// live selesai / chat tidak tersedia lagi
    Ended,
    /// tombol Stop
    Stopped,
}

fn run(hub: &Hub, key: &str, input: &str, stop: &AtomicBool, chat_slot: &ChatIdSlot, video_slot: &VideoSlot) {
    let p = Platform::Youtube;
    let input = input.trim();
    if input.is_empty() {
        hub.status(p, ConnState::Off, "Isi link live atau @handle channel di Pengaturan");
        return;
    }
    let agent = agent();
    let handle = if input.contains("watch?v=") || input.contains("/live/") || input.contains("youtu.be/") {
        None
    } else {
        parse_handle(input)
    };

    loop {
        // 1. Tentukan video live
        let vid = match &handle {
            Some(h) => match wait_for_live(hub, &agent, h, stop) {
                Some(v) => v,
                None => return,
            },
            None => parse_video_id(input),
        };
        *video_slot.lock().unwrap() = Some(vid.clone());

        // 2. Baca chat tanpa API; kalau gagal dan ada API key, pakai API
        let end = match scrape_chat(hub, &agent, &vid, stop) {
            Ok(e) => e,
            Err(e) if !key.is_empty() => {
                hub.status(p, ConnState::Connecting, format!("Mode tanpa API gagal ({e}), mencoba API..."));
                api_chat(hub, &agent, key, &vid, stop, chat_slot)
            }
            Err(e) => {
                hub.status(p, ConnState::Error, format!("{e}. Coba lagi 20 detik..."));
                if !nap(stop, Duration::from_secs(20)) {
                    return;
                }
                continue;
            }
        };
        *chat_slot.lock().unwrap() = None;
        match end {
            End::Stopped => return,
            End::Ended if handle.is_some() => {
                hub.status(p, ConnState::Connecting, "Live selesai. Menunggu live berikutnya...");
                if !nap(stop, Duration::from_secs(30)) {
                    return;
                }
            }
            End::Ended => {
                hub.status(p, ConnState::Off, "Live chat sudah berakhir");
                return;
            }
        }
    }
}

/// Cek youtube.com/@handle/live sampai channel sedang live. Return ID video.
fn wait_for_live(hub: &Hub, agent: &ureq::Agent, handle: &str, stop: &AtomicBool) -> Option<String> {
    let p = Platform::Youtube;
    let url = format!("https://www.youtube.com/{handle}/live");
    loop {
        hub.status(p, ConnState::Connecting, format!("Mencari live {handle}..."));
        match get_page(agent, &url) {
            Ok(page) => {
                let canonical = page
                    .find("rel=\"canonical\" href=\"")
                    .map(|i| &page[i + 23..])
                    .and_then(|s| s.split('"').next())
                    .unwrap_or("");
                if canonical.contains("watch?v=") {
                    return Some(parse_video_id(canonical));
                }
                hub.status(p, ConnState::Connecting, format!("{handle} belum live, cek lagi 30 detik..."));
            }
            Err(e) => hub.status(p, ConnState::Error, format!("{e} (cek lagi 30 detik)")),
        }
        if !nap(stop, Duration::from_secs(30)) {
            return None;
        }
    }
}

// ---------------- Mode tanpa API ----------------

fn scrape_chat(hub: &Hub, agent: &ureq::Agent, vid: &str, stop: &AtomicBool) -> Result<End, String> {
    let p = Platform::Youtube;
    hub.status(p, ConnState::Connecting, "Membuka live chat...");
    let page = get_page(agent, &format!("https://www.youtube.com/live_chat?is_popout=1&v={vid}"))?;
    let renderer = page
        .find("\"liveChatRenderer\"")
        .ok_or("Live chat tidak tersedia (live belum mulai, chat dimatikan, atau ditandai made for kids)")?;
    let mut continuation = find_str(&page[renderer..], "continuation").ok_or("Data live chat tidak ditemukan")?;
    let client_version = find_str(&page, "clientVersion").unwrap_or_else(|| "2.20241201.00.00".into());
    let api_key = find_str(&page, "INNERTUBE_API_KEY");
    let key_q = api_key.map(|k| format!("&key={k}")).unwrap_or_default();
    let ctx = json!({ "client": { "clientName": "WEB", "clientVersion": client_version, "hl": "id", "gl": "ID" } });
    let chat_url = format!("https://www.youtube.com/youtubei/v1/live_chat/get_live_chat?prettyPrint=false{key_q}");
    let meta_url = format!("https://www.youtube.com/youtubei/v1/updated_metadata?prettyPrint=false{key_q}");

    hub.status(p, ConnState::Live, format!("Tersambung ke {vid} (tanpa API)"));
    let mut seen: VecDeque<String> = VecDeque::new();
    let mut failures = 0;
    let mut last_viewers = Instant::now() - Duration::from_secs(60);

    loop {
        if stop.load(Ordering::Relaxed) {
            return Ok(End::Stopped);
        }
        // Jumlah penonton tiap 30 detik
        if last_viewers.elapsed() >= Duration::from_secs(30) {
            last_viewers = Instant::now();
            if let Ok(raw) = post_json(agent, &meta_url, &json!({ "context": ctx, "videoId": vid })) {
                if let Some(n) = find_str(&raw, "originalViewCount").and_then(|s| s.parse().ok()) {
                    hub.viewers(p, n);
                }
            }
        }

        let mut wait = Duration::from_secs(3);
        match post_json(agent, &chat_url, &json!({ "context": ctx, "continuation": continuation }))
            .and_then(|raw| serde_json::from_str::<Value>(&raw).map_err(|e| e.to_string()))
        {
            Ok(v) => {
                let lc = &v["continuationContents"]["liveChatContinuation"];
                if lc.is_null() {
                    return Ok(End::Ended);
                }
                failures = 0;
                let c = &lc["continuations"][0];
                let data = ["invalidationContinuationData", "timedContinuationData", "reloadContinuationData"]
                    .iter()
                    .map(|k| &c[*k])
                    .find(|d| !d.is_null())
                    .ok_or("Data lanjutan chat tidak ditemukan")?;
                match data["continuation"].as_str() {
                    Some(next) => continuation = next.to_string(),
                    None => return Ok(End::Ended),
                }
                if let Some(ms) = data["timeoutMs"].as_u64() {
                    wait = Duration::from_millis(ms.clamp(1000, 8000));
                }
                for action in lc["actions"].as_array().map(|a| a.as_slice()).unwrap_or(&[]) {
                    let item = &action["addChatItemAction"]["item"];
                    if item.is_null() {
                        continue;
                    }
                    let Some((id, msg)) = convert_item(item) else { continue };
                    if seen.contains(&id) {
                        continue;
                    }
                    seen.push_back(id);
                    if seen.len() > 500 {
                        seen.pop_front();
                    }
                    hub.chat(msg);
                }
                hub.status(p, ConnState::Live, format!("Tersambung ke {vid} (tanpa API)"));
            }
            Err(e) => {
                failures += 1;
                if failures >= 5 {
                    return Err(e);
                }
                hub.status(p, ConnState::Error, format!("{e} (mencoba lagi)"));
                wait = Duration::from_secs(5);
            }
        }
        if !nap(stop, wait) {
            return Ok(End::Stopped);
        }
    }
}

fn runs_text(runs: &Value) -> String {
    let mut out = String::new();
    for r in runs.as_array().map(|a| a.as_slice()).unwrap_or(&[]) {
        if let Some(t) = r["text"].as_str() {
            out.push_str(t);
        } else if !r["emoji"].is_null() {
            let e = &r["emoji"];
            if e["isCustomEmoji"].as_bool().unwrap_or(false) {
                out.push_str(e["shortcuts"][0].as_str().unwrap_or(""));
            } else {
                out.push_str(e["emojiId"].as_str().unwrap_or(""));
            }
        }
    }
    out
}

fn simple(v: &Value) -> String {
    v["simpleText"].as_str().map(String::from).unwrap_or_else(|| runs_text(&v["runs"]))
}

fn convert_item(item: &Value) -> Option<(String, ChatMsg)> {
    let (r, kind) = if !item["liveChatTextMessageRenderer"].is_null() {
        (&item["liveChatTextMessageRenderer"], Kind::Chat)
    } else if !item["liveChatPaidMessageRenderer"].is_null() {
        (&item["liveChatPaidMessageRenderer"], Kind::Donation)
    } else if !item["liveChatPaidStickerRenderer"].is_null() {
        (&item["liveChatPaidStickerRenderer"], Kind::Donation)
    } else if !item["liveChatMembershipItemRenderer"].is_null() {
        (&item["liveChatMembershipItemRenderer"], Kind::Member)
    } else {
        return None;
    };
    let id = r["id"].as_str().unwrap_or("").to_string();
    let name = simple(&r["authorName"]);
    let mut text = runs_text(&r["message"]["runs"]);
    if text.is_empty() {
        text = match kind {
            Kind::Member => {
                let sub = simple(&r["headerSubtext"]);
                if sub.is_empty() { "jadi member".into() } else { sub }
            }
            Kind::Donation if !item["liveChatPaidStickerRenderer"].is_null() => "kirim Super Sticker".into(),
            _ => String::new(),
        };
    }
    let mut m = ChatMsg::new(Platform::Youtube, kind, if name.is_empty() { "Penonton".into() } else { name }, text);
    let amount = simple(&r["purchaseAmountText"]);
    if !amount.is_empty() {
        m.amount = Some(amount);
    }
    for b in r["authorBadges"].as_array().map(|a| a.as_slice()).unwrap_or(&[]) {
        let b = &b["liveChatAuthorBadgeRenderer"];
        match b["icon"]["iconType"].as_str() {
            Some("OWNER") => m.owner = true,
            Some("MODERATOR") => m.moderator = true,
            _ if !b["customThumbnail"].is_null() => m.member = true,
            _ => {}
        }
    }
    Some((id, m))
}

// ---------------- Mode API (cadangan) ----------------

fn api_chat(hub: &Hub, agent: &ureq::Agent, key: &str, vid: &str, stop: &AtomicBool, slot: &ChatIdSlot) -> End {
    let p = Platform::Youtube;
    let details_url = format!("{API}/videos?part=liveStreamingDetails&id={vid}&key={key}");
    let quota_wait = |hub: &Hub| {
        hub.status(p, ConnState::Error, "Kuota YouTube API hari ini habis (reset sekitar jam 15:00 WIB)");
        Duration::from_secs(600)
    };

    hub.status(p, ConnState::Connecting, "Mencari live chat (API)...");
    let chat_id = loop {
        let wait = match get_json(agent, &details_url) {
            Ok(v) => match v["items"][0]["liveStreamingDetails"]["activeLiveChatId"].as_str() {
                Some(id) => break id.to_string(),
                None => {
                    hub.status(p, ConnState::Error, "Live chat belum aktif, coba lagi 15 detik...");
                    Duration::from_secs(15)
                }
            },
            Err(e) if e.contains("quota") => quota_wait(hub),
            Err(e) => {
                hub.status(p, ConnState::Error, format!("{e} (coba lagi 15 detik)"));
                Duration::from_secs(15)
            }
        };
        if !nap(stop, wait) {
            return End::Stopped;
        }
    };
    *slot.lock().unwrap() = Some(chat_id.clone());
    hub.status(p, ConnState::Live, format!("Tersambung ke {vid} (API)"));

    let mut page_token = String::new();
    let mut first = true;
    let mut last_viewers = Instant::now() - Duration::from_secs(60);
    loop {
        if last_viewers.elapsed() >= Duration::from_secs(60) {
            last_viewers = Instant::now();
            if let Ok(v) = get_json(agent, &details_url) {
                if let Some(n) = v["items"][0]["liveStreamingDetails"]["concurrentViewers"].as_str().and_then(|s| s.parse().ok()) {
                    hub.viewers(p, n);
                }
            }
        }
        let mut url = format!("{API}/liveChat/messages?liveChatId={chat_id}&part=snippet,authorDetails&maxResults=200&key={key}");
        if !page_token.is_empty() {
            url.push_str(&format!("&pageToken={page_token}"));
        }
        let mut wait = Duration::from_secs(10); // hemat kuota
        match get_json(agent, &url) {
            Ok(v) => {
                if let Some(t) = v["nextPageToken"].as_str() {
                    page_token = t.to_string();
                }
                if let Some(ms) = v["pollingIntervalMillis"].as_u64() {
                    wait = wait.max(Duration::from_millis(ms));
                }
                let items = v["items"].as_array().cloned().unwrap_or_default();
                let skip = if first { items.len().saturating_sub(5) } else { 0 };
                first = false;
                for it in items.iter().skip(skip) {
                    if let Some(msg) = convert_api(it) {
                        hub.chat(msg);
                    }
                }
                hub.status(p, ConnState::Live, format!("Tersambung ke {vid} (API)"));
            }
            Err(e) if e.contains("quota") => wait = quota_wait(hub),
            Err(e) => {
                let lower = e.to_lowercase();
                if lower.contains("ended") || lower.contains("not found") || lower.contains("disabled") {
                    return End::Ended;
                }
                hub.status(p, ConnState::Error, e);
                wait = Duration::from_secs(15);
            }
        }
        if !nap(stop, wait) {
            return End::Stopped;
        }
    }
}

fn convert_api(it: &Value) -> Option<ChatMsg> {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_inputs() {
        assert_eq!(parse_video_id("https://www.youtube.com/watch?v=qlwHlTptbZ8"), "qlwHlTptbZ8");
        assert_eq!(parse_video_id("https://youtube.com/live/_218ly6rlLo?si=x"), "_218ly6rlLo");
        assert_eq!(parse_handle("@meowzoo01").as_deref(), Some("@meowzoo01"));
        assert_eq!(parse_handle("https://www.youtube.com/@meowzoo01/live").as_deref(), Some("@meowzoo01"));
        assert_eq!(find_str(r#"{"a":"x\"y","continuation":"abc"}"#, "continuation").as_deref(), Some("abc"));
    }

    #[test]
    fn converts_scraped_item() {
        let item: Value = serde_json::from_str(r#"{"liveChatTextMessageRenderer":{"id":"1","authorName":{"simpleText":"@budi"},
            "message":{"runs":[{"text":"halo "},{"emoji":{"emojiId":"😀","isCustomEmoji":false}},{"emoji":{"isCustomEmoji":true,"shortcuts":[":yt:"]}}]},
            "authorBadges":[{"liveChatAuthorBadgeRenderer":{"icon":{"iconType":"MODERATOR"}}}]}}"#).unwrap();
        let (id, m) = convert_item(&item).unwrap();
        assert_eq!(id, "1");
        assert_eq!(m.name, "@budi");
        assert_eq!(m.text, "halo 😀:yt:");
        assert!(m.moderator);
        let paid: Value = serde_json::from_str(r#"{"liveChatPaidMessageRenderer":{"id":"2","authorName":{"simpleText":"Ani"},"purchaseAmountText":{"simpleText":"Rp20.000"}}}"#).unwrap();
        let (_, m) = convert_item(&paid).unwrap();
        assert_eq!(m.kind, Kind::Donation);
        assert_eq!(m.amount.as_deref(), Some("Rp20.000"));
    }
}
