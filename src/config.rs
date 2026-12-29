use directories::ProjectDirs;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LanguageMode {
    Auto,
    En,
    Mr,
    Hi,
}

impl LanguageMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            LanguageMode::Auto => "auto",
            LanguageMode::En => "en",
            LanguageMode::Mr => "mr",
            LanguageMode::Hi => "hi",
        }
    }

    pub fn from_str(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "auto" => Some(Self::Auto),
            "en" | "english" => Some(Self::En),
            "mr" | "mr-deva" | "marathi" => Some(Self::Mr),
            "hi" | "hi-deva" | "hindi" => Some(Self::Hi),
            _ => None,
        }
    }

    #[allow(dead_code)]
    pub fn display_label(&self) -> &'static str {
        match self {
            LanguageMode::Auto => "Auto (EN / मराठी / हिंदी)",
            LanguageMode::En => "English",
            LanguageMode::Mr => "मराठी",
            LanguageMode::Hi => "हिंदी",
        }
    }

    #[allow(dead_code)]
    pub fn short_badge(&self) -> &'static str {
        match self {
            LanguageMode::Auto => "AUTO",
            LanguageMode::En => "EN",
            LanguageMode::Mr => "मराठी",
            LanguageMode::Hi => "हिंदी",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub language: LanguageMode,
    pub last_detected_lang: String,
    pub shortcut: String,
    pub input_device: Option<String>,
    pub auto_paste: bool,
    pub restore_clipboard: bool,
    pub append_trailing_space: bool,
    pub auto_stop_silence_sec: f32,
    pub beam_width: usize,
    pub use_paragraphs: bool,
    pub context_bias: String,
    pub show_overlay: bool,
    pub theme: String,
    pub threads: usize,
    pub max_history: usize,
    pub minimize_to_tray_on_close: bool,
}

impl Default for AppConfig {
    fn default() -> Self {
        let default_threads = std::thread::available_parallelism()
            .map(|n| n.get().clamp(1, 4))
            .unwrap_or(2);
        Self {
            language: LanguageMode::Auto,
            last_detected_lang: "en".to_string(),
            shortcut: "Ctrl+Shift+Space".to_string(),
            input_device: None,
            auto_paste: true,
            restore_clipboard: true,
            append_trailing_space: true,
            auto_stop_silence_sec: 2.0,
            beam_width: 4,
            use_paragraphs: true,
            context_bias: String::new(),
            show_overlay: true,
            theme: "system".to_string(),
            threads: default_threads,
            max_history: 100,
            minimize_to_tray_on_close: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HistoryEntry {
    pub id: u64,
    pub timestamp: u64,
    pub lang: String,
    pub text: String,
    pub duration_sec: f32,
    pub pasted: bool,
    pub confidence: Option<f32>,
}

pub fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn config_dir() -> PathBuf {
    ProjectDirs::from("io", "tinyasr", "tinyasr-voice")
        .map(|d| d.config_dir().to_path_buf())
        .unwrap_or_else(|| PathBuf::from(".tinyasr-voice"))
}

pub fn data_dir() -> PathBuf {
    ProjectDirs::from("io", "tinyasr", "tinyasr-voice")
        .map(|d| d.data_dir().to_path_buf())
        .unwrap_or_else(|| PathBuf::from(".tinyasr-voice"))
}

pub fn models_dir() -> PathBuf {
    if let Ok(custom) = std::env::var("TINYASR_MODELS_DIR") {
        let p = PathBuf::from(custom);
        if !p.as_os_str().is_empty() {
            return p;
        }
    }
    data_dir().join("models")
}

pub fn config_path() -> PathBuf {
    config_dir().join("config.json")
}

pub fn history_path() -> PathBuf {
    data_dir().join("history.json")
}

pub fn ipc_socket_path() -> PathBuf {
    #[cfg(unix)]
    {
        if let Ok(runtime) = std::env::var("XDG_RUNTIME_DIR") {
            let p = PathBuf::from(runtime).join("tinyasr-voice.sock");
            return p;
        }
        let user = std::env::var("USER").unwrap_or_else(|_| "user".to_string());
        std::env::temp_dir().join(format!("tinyasr-voice-{user}.sock"))
    }
    #[cfg(not(unix))]
    {
        data_dir().join("ipc.port")
    }
}

pub fn load_config() -> AppConfig {
    let path = config_path();
    fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn save_config(cfg: &AppConfig) {
    let path = config_path();
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_string_pretty(cfg) {
        let _ = fs::write(path, json);
    }
}

pub fn load_history() -> Vec<HistoryEntry> {
    let path = history_path();
    fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn save_history(entries: &[HistoryEntry]) -> Result<(), String> {
    let path = history_path();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("Failed to create history dir {}: {e}", parent.display()))?;
    }
    let json = serde_json::to_string_pretty(entries)
        .map_err(|e| format!("Failed to serialize history: {e}"))?;
    fs::write(&path, json)
        .map_err(|e| format!("Failed to write history {}: {e}", path.display()))
}
