//! Login Google (OAuth untuk aplikasi desktop) dan kirim komentar ke chat YouTube.
use crate::model::*;
use serde_json::Value;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const SCOPE: &str = "https://www.googleapis.com/auth/youtube.force-ssl";
const TOKEN_URL: &str = "https://oauth2.googleapis.com/token";

/// access token sementara + kapan kedaluwarsa
pub type TokenCache = Arc<Mutex<Option<(String, Instant)>>>;

/// Jeda cek subscriber saat live. Saat tidak live tidak ada pengecekan sama sekali.
const LIVE_INTERVAL: Duration = Duration::from_secs(12);

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(20)))
        .build()
        .into()
}

pub fn urlencode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

fn urldecode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < bytes.len() => {
                if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                    out.push(v);
                    i += 2;
                }
            }
            b => out.push(b),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn api_error(v: &Value) -> Option<String> {
    let e = v.get("error")?;
    Some(
        e["message"]
            .as_str()
            .or(v["error_description"].as_str())
            .or(e.as_str())
            .unwrap_or("error")
            .to_string(),
    )
}

/// Buka link di browser bawaan.
pub fn open_browser(url: &str) {
    #[cfg(windows)]
    let _ = std::process::Command::new("rundll32").args(["url.dll,FileProtocolHandler", url]).spawn();
    #[cfg(not(windows))]
    let _ = std::process::Command::new("xdg-open").arg(url).spawn();
}

/// Login Google lewat browser. Hasilnya dikirim sebagai Event::YtLogin.
pub fn login(hub: Hub, client_id: String, client_secret: String) {
    std::thread::spawn(move || {
        let result = do_login(&client_id, &client_secret);
        hub.event(Event::YtLogin(result));
    });
}

fn do_login(client_id: &str, client_secret: &str) -> Result<(String, String), String> {
    if client_id.is_empty() || client_secret.is_empty() {
        return Err("Isi Client ID dan Client Secret dulu".into());
    }
    let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let redirect = format!("http://127.0.0.1:{port}");
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let state = format!("{:x}{:x}", nanos, std::process::id());
    let url = format!(
        "https://accounts.google.com/o/oauth2/v2/auth?client_id={}&redirect_uri={}&response_type=code&scope={}&access_type=offline&prompt=consent&state={}",
        urlencode(client_id),
        urlencode(&redirect),
        urlencode(SCOPE),
        state
    );
    open_browser(&url);

    // Tunggu browser kembali membawa kode login (maks. 5 menit)
    listener.set_nonblocking(true).ok();
    let deadline = Instant::now() + Duration::from_secs(300);
    let code = loop {
        if Instant::now() > deadline {
            return Err("Login dibatalkan (waktu habis)".into());
        }
        let Ok((mut stream, _)) = listener.accept() else {
            std::thread::sleep(Duration::from_millis(200));
            continue;
        };
        stream.set_nonblocking(false).ok();
        let mut line = String::new();
        BufReader::new(stream.try_clone().map_err(|e| e.to_string())?).read_line(&mut line).ok();
        let query = line.split_whitespace().nth(1).unwrap_or("").split_once('?').map(|x| x.1).unwrap_or("").to_string();
        let get = |k: &str| {
            query.split('&').find_map(|kv| kv.split_once('=').filter(|(a, _)| *a == k).map(|(_, v)| urldecode(v)))
        };
        let (ok, body) = match (get("code"), get("error")) {
            (Some(c), _) if get("state").as_deref() == Some(state.as_str()) => (Some(c), "Login berhasil! Silakan kembali ke aplikasi Meowzoo Chat."),
            (_, Some(_)) => (None, "Login dibatalkan. Kamu bisa menutup halaman ini."),
            _ => {
                let _ = stream.write_all(b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n");
                continue; // permintaan lain (mis. favicon)
            }
        };
        let html = format!("<html><body style='font-family:sans-serif;background:#12141c;color:#fff;text-align:center;padding-top:80px'><h2>{body}</h2></body></html>");
        let _ = stream.write_all(
            format!("HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{html}", html.len()).as_bytes(),
        );
        match ok {
            Some(c) => break c,
            None => return Err("Login dibatalkan".into()),
        }
    };

    let agent = agent();
    let mut resp = agent
        .post(TOKEN_URL)
        .send_form([
            ("code", code.as_str()),
            ("client_id", client_id),
            ("client_secret", client_secret),
            ("redirect_uri", redirect.as_str()),
            ("grant_type", "authorization_code"),
        ])
        .map_err(|e| format!("Gagal menghubungi Google: {e}"))?;
    let v: Value = resp.body_mut().read_json().map_err(|e| e.to_string())?;
    if let Some(e) = api_error(&v) {
        return Err(e);
    }
    let refresh = v["refresh_token"].as_str().ok_or("Google tidak memberi refresh token")?.to_string();
    let access = v["access_token"].as_str().unwrap_or("");

    // Nama channel yang dipakai login
    let name = agent
        .get("https://www.googleapis.com/youtube/v3/channels?part=snippet&mine=true")
        .header("Authorization", format!("Bearer {access}"))
        .call()
        .ok()
        .and_then(|mut r| r.body_mut().read_json::<Value>().ok())
        .and_then(|v| v["items"][0]["snippet"]["title"].as_str().map(String::from))
        .unwrap_or_else(|| "akun Google".into());
    Ok((refresh, name))
}

fn access_token(agent: &ureq::Agent, id: &str, secret: &str, refresh: &str, cache: &TokenCache) -> Result<String, String> {
    if let Some((tok, exp)) = cache.lock().unwrap().clone() {
        if Instant::now() < exp {
            return Ok(tok);
        }
    }
    let mut resp = agent
        .post(TOKEN_URL)
        .send_form([
            ("client_id", id),
            ("client_secret", secret),
            ("refresh_token", refresh),
            ("grant_type", "refresh_token"),
        ])
        .map_err(|e| format!("Gagal menghubungi Google: {e}"))?;
    let v: Value = resp.body_mut().read_json().map_err(|e| e.to_string())?;
    if let Some(e) = api_error(&v) {
        return Err(format!("Login Google kedaluwarsa, login ulang ({e})"));
    }
    let tok = v["access_token"].as_str().ok_or("Token kosong")?.to_string();
    let secs = v["expires_in"].as_u64().unwrap_or(3600).saturating_sub(60);
    *cache.lock().unwrap() = Some((tok.clone(), Instant::now() + Duration::from_secs(secs)));
    Ok(tok)
}

pub struct SendArgs {
    pub client_id: String,
    pub client_secret: String,
    pub refresh_token: String,
    pub chat_id: Option<String>,
    pub video_id: Option<String>,
    pub text: String,
}

pub fn send(hub: Hub, a: SendArgs, cache: TokenCache) {
    std::thread::spawn(move || {
        let r = (|| -> Result<(), String> {
            if a.refresh_token.is_empty() {
                return Err("Belum login Google (⚙ → Kirim komentar)".into());
            }
            let agent = agent();
            let tok = access_token(&agent, &a.client_id, &a.client_secret, &a.refresh_token, &cache)?;
            // Mode tanpa API tidak punya liveChatId, jadi cari dulu dari ID video
            let chat_id = match a.chat_id {
                Some(c) => c,
                None => {
                    let vid = a.video_id.ok_or("YouTube belum tersambung ke live")?;
                    let mut r = agent
                        .get(&format!("https://www.googleapis.com/youtube/v3/videos?part=liveStreamingDetails&id={vid}"))
                        .header("Authorization", format!("Bearer {tok}"))
                        .call()
                        .map_err(|e| format!("Gagal menghubungi YouTube: {e}"))?;
                    let v: Value = r.body_mut().read_json().map_err(|e| e.to_string())?;
                    if let Some(e) = api_error(&v) {
                        return Err(e);
                    }
                    v["items"][0]["liveStreamingDetails"]["activeLiveChatId"]
                        .as_str()
                        .ok_or("Live chat belum aktif")?
                        .to_string()
                }
            };
            let body = serde_json::json!({
                "snippet": {
                    "liveChatId": chat_id,
                    "type": "textMessageEvent",
                    "textMessageDetails": { "messageText": a.text }
                }
            });
            let mut resp = agent
                .post("https://www.googleapis.com/youtube/v3/liveChat/messages?part=snippet")
                .header("Authorization", format!("Bearer {tok}"))
                .send_json(&body)
                .map_err(|e| format!("Gagal mengirim: {e}"))?;
            let v: Value = resp.body_mut().read_json().unwrap_or(Value::Null);
            match api_error(&v) {
                Some(e) => Err(e),
                None => Ok(()),
            }
        })();
        hub.event(Event::SendResult(Platform::Youtube, r));
    });
}

/// Pantau subscriber baru channel (butuh login Google). 1 kuota API per cek.
/// Hemat kuota: cek tiap 12 detik hanya saat YouTube sedang live; saat tidak live 0 kuota.
/// Hanya subscriber yang langganannya publik yang terlihat.
pub fn watch_subscribers(
    hub: Hub,
    client_id: String,
    client_secret: String,
    refresh: String,
    cache: TokenCache,
    live: Arc<AtomicBool>,
) -> Arc<AtomicBool> {
    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    std::thread::spawn(move || {
        let agent = agent();
        let mut seen: HashSet<String> = HashSet::new();
        let mut first = true;
        let mut warned = false;
        while !flag.load(Ordering::Relaxed) {
            // Tidak live: tunggu saja tanpa memakai kuota
            if !live.load(Ordering::Relaxed) {
                // live berikutnya mulai dari daftar baru (tidak memunculkan subscriber lama)
                first = true;
                seen.clear();
                std::thread::sleep(Duration::from_millis(500));
                continue;
            }
            let r = (|| -> Result<Vec<(String, String)>, String> {
                let tok = access_token(&agent, &client_id, &client_secret, &refresh, &cache)?;
                let mut resp = agent
                    .get("https://www.googleapis.com/youtube/v3/subscriptions?part=subscriberSnippet&myRecentSubscribers=true&maxResults=50")
                    .header("Authorization", format!("Bearer {tok}"))
                    .call()
                    .map_err(|e| format!("Gagal menghubungi YouTube: {e}"))?;
                let v: Value = resp.body_mut().read_json().map_err(|e| e.to_string())?;
                if let Some(e) = api_error(&v) {
                    return Err(e);
                }
                Ok(v["items"]
                    .as_array()
                    .map(|a| a.as_slice())
                    .unwrap_or(&[])
                    .iter()
                    .filter_map(|it| {
                        let s = &it["subscriberSnippet"];
                        Some((s["channelId"].as_str()?.to_string(), s["title"].as_str().unwrap_or("Penonton").to_string()))
                    })
                    .collect())
            })();
            match r {
                Ok(list) => {
                    warned = false;
                    // dari yang paling lama ke paling baru
                    for (id, name) in list.into_iter().rev() {
                        if seen.insert(id) && !first {
                            hub.chat(ChatMsg::new(Platform::Youtube, Kind::Subscribe, name, "baru subscribe! 🔔"));
                        }
                    }
                    first = false;
                }
                Err(e) if !warned => {
                    warned = true;
                    hub.event(Event::Info(false, format!("Notifikasi subscriber YouTube: {e}")));
                }
                Err(_) => {}
            }
            let checked = Instant::now();
            loop {
                if flag.load(Ordering::Relaxed) {
                    break;
                }
                if checked.elapsed() >= LIVE_INTERVAL || !live.load(Ordering::Relaxed) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(300));
            }
        }
    });
    stop
}
