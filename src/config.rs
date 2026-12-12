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
