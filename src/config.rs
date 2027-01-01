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
    pub max_listen_sec: u32,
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
            max_listen_sec: 60,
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

pub fn export_dir() -> PathBuf {
    if let Some(user_dirs) = directories::UserDirs::new() {
        if let Some(dl) = user_dirs.download_dir() {
            return dl.to_path_buf();
        }
        if let Some(docs) = user_dirs.document_dir() {
            return docs.to_path_buf();
        }
    }
    data_dir()
}

pub fn sanitize_export_filename(name: &str) -> String {
    let base = std::path::Path::new(name)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("tinyasr-dictations.txt");
    let cleaned: String = base
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    let trimmed = cleaned.trim().trim_matches('.');
    if trimmed.is_empty() {
        "tinyasr-dictations.txt".to_string()
    } else if trimmed.to_ascii_lowercase().ends_with(".txt") {
        trimmed.to_string()
    } else {
        format!("{trimmed}.txt")
    }
}

pub fn write_export_file(filename: &str, content: &str) -> Result<PathBuf, String> {
    let dir = export_dir();
    fs::create_dir_all(&dir)
        .map_err(|e| format!("Failed to create export folder {}: {e}", dir.display()))?;
    let safe_name = sanitize_export_filename(filename);
    let path = dir.join(safe_name);
    #[cfg(target_os = "windows")]
    let final_content = content.replace("\r\n", "\n").replace('\n', "\r\n");
    #[cfg(not(target_os = "windows"))]
    let final_content = content.to_string();
    fs::write(&path, final_content.as_bytes())
        .map_err(|e| format!("Failed to write {}: {e}", path.display()))?;
    Ok(path)
}

/// Formats history entries chronologically (oldest -> newest) with UTC timestamps (used by CLI --export).
pub fn format_history_export(entries: &[HistoryEntry]) -> String {
    let mut ordered: Vec<&HistoryEntry> = entries.iter().collect();
    ordered.sort_by_key(|e| (e.timestamp, e.id));

    let mut out = String::new();
    out.push_str("TinyASR Voice — Exported Dictations\n");
    out.push_str(&format!("Exported (UTC): {}\n", format_unix_utc(now_unix())));
    out.push_str(&format!("Total entries: {}\n", ordered.len()));
    out.push_str("============================================================\n\n");

    for entry in ordered {
        let lang_name = match entry.lang.to_ascii_lowercase().as_str() {
            l if l.starts_with("mr") => "मराठी (Marathi)",
            l if l.starts_with("hi") => "हिंदी (Hindi)",
            _ => "English",
        };
        out.push_str(&format!(
            "[{} UTC] [{}] ({:.1}s)\n{}\n\n",
            format_unix_utc(entry.timestamp),
            lang_name,
            entry.duration_sec,
            entry.text.trim()
        ));
    }
    out
}

/// Howard Hinnant civil_from_days UTC formatter: YYYY-MM-DD HH:MM:SS.
pub fn format_unix_utc(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let sod = secs % 86_400;
    let hour = sod / 3_600;
    let min = (sod % 3_600) / 60;
    let sec = sod % 60;

    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + if m <= 2 { 1 } else { 0 };
    format!("{year:04}-{m:02}-{d:02} {hour:02}:{min:02}:{sec:02}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sanitize_export_filename() {
        assert_eq!(sanitize_export_filename("../../evil:name?.txt"), "evil_name_.txt");
        assert_eq!(sanitize_export_filename("dictations"), "dictations.txt");
    }

    #[test]
    fn test_format_unix_utc() {
        assert_eq!(format_unix_utc(0), "1970-01-01 00:00:00");
        assert_eq!(format_unix_utc(1_767_049_071), "2025-12-29 22:57:51");
    }

    #[test]
    fn test_format_history_export() {
        let entries = vec![
            HistoryEntry { id: 2, timestamp: 1_767_049_071, lang: "mr".into(), text: "नमस्कार".into(), duration_sec: 1.5, pasted: true, confidence: None },
            HistoryEntry { id: 1, timestamp: 1_767_049_000, lang: "en".into(), text: "Hello".into(), duration_sec: 1.2, pasted: true, confidence: None },
        ];
        let txt = format_history_export(&entries);
        assert!(txt.contains("Total entries: 2"));
        assert!(txt.find("Hello").unwrap() < txt.find("नमस्कार").unwrap());
        assert!(txt.contains("मराठी (Marathi)"));
    }
}
