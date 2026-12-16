use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub youtube_api_key: String,
    pub youtube_video: String,
    pub tiktok_username: String,
    pub euler_api_key: String,
    pub overlay_port: u16,
    pub always_on_top: bool,
    pub float_opacity: f32,
    pub float_size: [f32; 2],
    pub hide_from_capture: bool,
    // Kirim komentar
    pub youtube_client_id: String,
    pub youtube_client_secret: String,
    pub youtube_refresh_token: String,
    pub youtube_account: String,
    pub tiktok_session_id: String,
    pub tiktok_target_idc: String,
    pub quick_commands: String,
    pub bot_names: String,
    pub hide_bots_in_overlay: bool,
    pub send_youtube: bool,
    pub send_tiktok: bool,
    pub colorful_text: bool,
    pub notify_yt_subs: bool,
    pub notify_tt_follow: bool,
    pub notify_sound: bool,
    pub notify_overlay: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            youtube_api_key: String::new(),
            youtube_video: String::new(),
            tiktok_username: "meowzoo01".into(),
            euler_api_key: String::new(),
            overlay_port: 3000,
            always_on_top: false,
            float_opacity: 0.78,
            float_size: [380.0, 460.0],
            hide_from_capture: true,
            youtube_client_id: String::new(),
            youtube_client_secret: String::new(),
            youtube_refresh_token: String::new(),
            youtube_account: String::new(),
            tiktok_session_id: String::new(),
            tiktok_target_idc: String::new(),
            quick_commands: "!request, !vote, !mabar, !discord".into(),
            bot_names: "Nightbot, StreamElements, Streamlabs, Moobot, Fossabot".into(),
            hide_bots_in_overlay: true,
            send_youtube: true,
            send_tiktok: false,
            colorful_text: true,
            notify_yt_subs: true,
            notify_tt_follow: true,
            notify_sound: true,
            notify_overlay: true,
        }
    }
}

/// Folder tempat .exe berada (atau folder kerja saat `cargo run`).
pub fn app_dir() -> PathBuf {
    let exe_dir = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.to_path_buf()));
    if let Some(d) = &exe_dir {
        if d.join("helper").exists() {
            return d.clone();
        }
    }
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

fn path() -> PathBuf {
    app_dir().join("config.json")
}

impl Config {
    pub fn load() -> Self {
        std::fs::read_to_string(path())
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }
    pub fn save(&self) {
        if let Ok(s) = serde_json::to_string_pretty(self) {
            let _ = std::fs::write(path(), s);
        }
    }
}

/// Pecah teks "a, b, c" menjadi daftar.
pub fn split_list(s: &str) -> Vec<String> {
    s.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect()
}
