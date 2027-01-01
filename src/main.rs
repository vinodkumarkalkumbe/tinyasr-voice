mod audio;
mod config;
mod engine;
mod hotkey;
mod ipc;
mod models;
mod paste;
mod tray;

use audio::AudioCapture;
use config::{AppConfig, HistoryEntry, LanguageMode};
use engine::{apply_session_events, format_words, normalize_lang, read_wav_16k_mono, AsrEngine, TranscriptResult, LID_AT, LID_MOVE};
use global_hotkey::{GlobalHotKeyEvent, HotKeyState};
use hotkey::HotkeyHandle;
use ipc::IpcCommand;
use serde::Serialize;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use tao::dpi::{LogicalPosition, LogicalSize};
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use tao::window::{Window, WindowBuilder};
use tinyasr::{Word, SAMPLE_RATE};
use tray::TrayHandle;
use tray_icon::menu::MenuEvent;
use wry::WebViewBuilder;

const MAIN_HTML: &str = include_str!("../ui/index.html");
const OVERLAY_HTML: &str = include_str!("../ui/overlay.html");

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Phase {
    MissingModels,
    Downloading,
    Loading,
    Ready,
    Listening,
    Processing,
}

enum WorkerMsg {
    Samples(Vec<f32>),
    Stop,
    Cancel,
}

#[derive(Debug)]
enum SessionEvent {
    Partial { text: String, lang: String },
    DetectedLang {
        lang: String,
        #[allow(dead_code)]
        prob: f32,
    },
    AutoStop,
    Finished(Result<TranscriptResult, String>),
}

#[derive(Debug)]
enum AppEvent {
    UiMsg(String),
    OverlayMsg(String),
    Ipc(IpcCommand),
    HotkeyPressed,
    TrayMenu(tray_icon::menu::MenuId),
    DownloadProgress(models::DownloadProgress),
    DownloadFinished(Result<(), String>),
    EngineLoaded(Result<Arc<AsrEngine>, String>),
    Session(SessionEvent),
    LevelTick,
    HideOverlay,
}

#[derive(Serialize)]
struct UiStateSnapshot<'a> {
    phase: Phase,
    language: &'static str,
    detected_lang: &'a str,
    transcript: &'a str,
    is_partial: bool,
    elapsed_sec: f32,
    config: &'a AppConfig,
    history: &'a [HistoryEntry],
    models: Vec<models::ModelStatus>,
    models_dir: String,
    devices: &'a [audio::AudioDeviceInfo],
    wayland: bool,
    hotkey_ok: bool,
    hotkey_error: Option<&'a str>,
}

struct AppState {
    config: AppConfig,
    history: Vec<HistoryEntry>,
    cached_devices: Vec<audio::AudioDeviceInfo>,
    phase: Phase,
    detected_lang: String,
    transcript: String,
    is_partial: bool,
    engine: Option<Arc<AsrEngine>>,
    hotkey: HotkeyHandle,
    hotkey_error: Option<String>,
    audio: Option<AudioCapture>,
    worker_tx: Option<Sender<WorkerMsg>>,
    target_window: Option<String>,
    listen_started: Option<Instant>,
    rms: Arc<Mutex<f32>>,
    tick_stop: Option<Arc<AtomicBool>>,
    overlay_hide_gen: u64,
    next_hist_id: u64,
    last_exported_path: Option<PathBuf>,
    ui_ready: bool,
    wayland: bool,
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(code) = handle_cli(&args) {
        std::process::exit(code);
    }

    let start_hidden = args.iter().any(|a| a == "--hidden");
    run_gui(start_hidden);
}

fn handle_cli(args: &[String]) -> Option<i32> {
    if args.is_empty() {
        return None;
    }

    if args.iter().any(|a| a == "-h" || a == "--help") {
        println!(
            "TinyASR Voice — Offline English, Marathi & Hindi Desktop Dictation\n\n\
             Usage:\n\
               tinyasr-voice                               Start desktop app\n\
               tinyasr-voice --hidden                      Start minimized to system tray\n\
               tinyasr-voice --toggle                      Toggle listening (for Wayland shortcuts)\n\
               tinyasr-voice --start | --stop | --cancel   Control running instance\n\
               tinyasr-voice --show                        Show main window\n\
               tinyasr-voice --lang auto|en|mr|hi          Switch language on running instance\n\
               tinyasr-voice --quit                        Quit running instance\n\
               tinyasr-voice --download-models             Download required speech models\n\
               tinyasr-voice --export <file.txt>           Export saved dictations with timestamps\n\
               tinyasr-voice --transcribe <file.wav> [--lang auto|en|mr|hi] [--beam 4]\n\
                                                           Transcribe a WAV file headlessly (JSON output)"
        );
        return Some(0);
    }

    if args.iter().any(|a| a == "--download-models") {
        println!("Models directory: {}", config::models_dir().display());
        let res = models::download_missing(false, |p| {
            if p.stage == "decompressing" {
                println!("[{}/{}] Decompressing {}...", p.file_index, p.total_files, p.label);
            } else if let Some(total) = p.total_bytes {
                let pct = (p.downloaded_bytes as f64 / total.max(1) as f64) * 100.0;
                println!(
                    "[{}/{}] {} — {:.1}% ({:.1}/{:.1} MiB)",
                    p.file_index,
                    p.total_files,
                    p.label,
                    pct,
                    p.downloaded_bytes as f64 / 1_048_576.0,
                    total as f64 / 1_048_576.0
                );
            }
        });
        return match res {
            Ok(()) => {
                println!("All models ready.");
                Some(0)
            }
            Err(e) => {
                eprintln!("Error: {e}");
                Some(1)
            }
        };
    }

    if let Some(pos) = args.iter().position(|a| a == "--transcribe") {
        let Some(wav_path) = args.get(pos + 1) else {
            eprintln!("Usage: tinyasr-voice --transcribe <file.wav> [--lang auto|en|mr|hi] [--beam 4]");
            return Some(1);
        };
        let mut mode = LanguageMode::Auto;
        if let Some(lp) = args.iter().position(|a| a == "--lang")
            && let Some(lv) = args.get(lp + 1)
        {
            match LanguageMode::from_str(lv) {
                Some(m) => mode = m,
                None => {
                    eprintln!("Invalid language '{lv}'. Use auto, en, mr, or hi.");
                    return Some(1);
                }
            }
        }
        let beam: usize = args
            .iter()
            .position(|a| a == "--beam")
            .and_then(|bp| args.get(bp + 1))
            .and_then(|v| v.parse().ok())
            .unwrap_or(4);

        if !models::all_required_present() {
            eprintln!("Models missing. Run `tinyasr-voice --download-models` first.");
            return Some(1);
        }
        let cfg = config::load_config();
        let engine = match AsrEngine::load(cfg.threads, cfg.use_paragraphs) {
            Ok(e) => e,
            Err(e) => {
                eprintln!("Failed to load models: {e}");
                return Some(1);
            }
        };
        let pcm = match read_wav_16k_mono(&PathBuf::from(wav_path)) {
            Ok(p) => p,
            Err(e) => {
                eprintln!("{e}");
                return Some(1);
            }
        };
        let res = match engine.transcribe_pcm(&pcm, mode, &cfg.last_detected_lang, beam, &cfg.context_bias) {
            Ok(r) => r,
            Err(e) => {
                eprintln!("Transcription failed: {e}");
                return Some(1);
            }
        };
        let json = serde_json::json!({
            "lang": res.lang,
            "text": res.text,
            "confidence": res.confidence,
            "duration_sec": res.duration_sec,
        });
        println!("{}", serde_json::to_string_pretty(&json).unwrap_or_default());
        return Some(0);
    }

    if let Some(pos) = args.iter().position(|a| a == "--export") {
        let Some(out_path) = args.get(pos + 1) else {
            eprintln!("Usage: tinyasr-voice --export <output.txt>");
            return Some(1);
        };
        let entries = config::load_history();
        let text = config::format_history_export(&entries);
        #[cfg(target_os = "windows")]
        let text = text.replace('\n', "\r\n");
        return match std::fs::write(out_path, text.as_bytes()) {
            Ok(()) => {
                println!("Exported {} entries to {out_path}", entries.len());
                Some(0)
            }
            Err(e) => {
                eprintln!("Failed to export to {out_path}: {e}");
                Some(1)
            }
        };
    }

    // IPC control commands targeting an already-running instance.
    let cmd = if args.iter().any(|a| a == "--toggle") {
        Some(IpcCommand::Toggle)
    } else if args.iter().any(|a| a == "--start") {
        Some(IpcCommand::Start)
    } else if args.iter().any(|a| a == "--stop") {
        Some(IpcCommand::Stop)
    } else if args.iter().any(|a| a == "--cancel") {
        Some(IpcCommand::Cancel)
    } else if args.iter().any(|a| a == "--show") {
        Some(IpcCommand::Show)
    } else if args.iter().any(|a| a == "--quit") {
        Some(IpcCommand::Quit)
    } else if let Some(lp) = args.iter().position(|a| a == "--lang") {
        args.get(lp + 1).map(|l| IpcCommand::SetLang(l.clone()))
    } else {
        None
    };

    if let Some(c) = cmd {
        if ipc::try_send(&c) {
            return Some(0);
        }
        eprintln!("TinyASR Voice is not currently running.");
        return Some(1);
    }

    if args.iter().any(|a| a == "--hidden") {
        return None;
    }

    None
}

fn run_gui(start_hidden: bool) {
    // If already running, bring it to front and exit.
    if !start_hidden && ipc::try_send(&IpcCommand::Show) {
        return;
    }

    let event_loop = EventLoopBuilder::<AppEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();

    let cfg = config::load_config();
    let history = config::load_history();
    let next_hist_id = history.iter().map(|h| h.id).max().unwrap_or(0) + 1;
    let initial_lang = cfg.language;
    let initial_detected = cfg.last_detected_lang.clone();

    let wayland = hotkey::is_wayland();
    let mut hotkey = HotkeyHandle::new();
    let hotkey_error = match hotkey.register(&cfg.shortcut) {
        Ok(()) => None,
        Err(e) => Some(e),
    };

    let tray = TrayHandle::new(initial_lang);

    // Forward global hotkey events into the tao event loop.
    {
        let p = proxy.clone();
        let hk_receiver = GlobalHotKeyEvent::receiver().clone();
        thread::spawn(move || {
            while let Ok(ev) = hk_receiver.recv() {
                if ev.state == HotKeyState::Pressed {
                    let _ = p.send_event(AppEvent::HotkeyPressed);
                }
            }
        });
    }

    // Forward tray menu events.
    {
        let p = proxy.clone();
        let menu_rx = MenuEvent::receiver().clone();
        thread::spawn(move || {
            while let Ok(ev) = menu_rx.recv() {
                let _ = p.send_event(AppEvent::TrayMenu(ev.id));
            }
        });
    }

    // Single-instance IPC server (also used for Wayland OS-level keyboard shortcuts).
    {
        let p = proxy.clone();
        ipc::start_server(move |cmd| {
            let _ = p.send_event(AppEvent::Ipc(cmd));
        });
    }

    // Build main window.
    let main_window = WindowBuilder::new()
        .with_title("TinyASR Voice")
        .with_inner_size(LogicalSize::new(680.0, 740.0))
        .with_min_inner_size(LogicalSize::new(460.0, 520.0))
        .with_visible(!start_hidden)
        .build(&event_loop)
        .expect("Failed to create main window");

    let main_webview = {
        let p = proxy.clone();
        let builder = WebViewBuilder::new()
            .with_html(MAIN_HTML)
            .with_ipc_handler(move |req| {
                let _ = p.send_event(AppEvent::UiMsg(req.body().to_string()));
            });
        build_webview(builder, &main_window, "main")
    };

    // Build floating always-on-top dictation pill overlay (hidden until listening).
    let mut overlay_builder = WindowBuilder::new()
        .with_title("TinyASR Dictation")
        .with_inner_size(LogicalSize::new(380.0, 64.0))
        .with_decorations(false)
        .with_transparent(true)
        .with_always_on_top(true)
        .with_resizable(false)
        .with_focused(false)
        .with_visible(false);
    #[cfg(target_os = "linux")]
    {
        use tao::platform::unix::WindowBuilderExtUnix;
        overlay_builder = overlay_builder.with_skip_taskbar(true);
    }
    let overlay_window = overlay_builder
        .build(&event_loop)
        .expect("Failed to create overlay window");

    position_overlay(&overlay_window);

    let overlay_webview = {
        let p = proxy.clone();
        let builder = WebViewBuilder::new()
            .with_html(OVERLAY_HTML)
            .with_transparent(true)
            .with_ipc_handler(move |req| {
                let _ = p.send_event(AppEvent::OverlayMsg(req.body().to_string()));
            });
        build_webview(builder, &overlay_window, "overlay")
    };

    let initial_phase = if models::all_required_present() {
        Phase::Loading
    } else {
        Phase::MissingModels
    };

    let cached_devices = AudioCapture::list_input_devices();

    let mut state = AppState {
        config: cfg,
        history,
        cached_devices,
        phase: initial_phase,
        detected_lang: initial_detected,
        transcript: String::new(),
        is_partial: false,
        engine: None,
        hotkey,
        hotkey_error,
        audio: None,
        worker_tx: None,
        target_window: None,
        listen_started: None,
        rms: Arc::new(Mutex::new(0.0)),
        tick_stop: None,
        overlay_hide_gen: 0,
        next_hist_id,
        last_exported_path: None,
        ui_ready: false,
        wayland,
    };

    // If models are already present, load them immediately in the background.
    if state.phase == Phase::Loading {
        spawn_load_engine(state.config.threads, state.config.use_paragraphs, proxy.clone());
    }

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;

        match event {
            Event::WindowEvent {
                window_id,
                event: WindowEvent::CloseRequested,
                ..
            } => {
                if window_id == main_window.id() {
                    if state.config.minimize_to_tray_on_close {
                        main_window.set_visible(false);
                    } else {
                        shutdown_state(&mut state);
                        *control_flow = ControlFlow::Exit;
                    }
                } else if window_id == overlay_window.id() {
                    overlay_window.set_visible(false);
                }
            }
            Event::UserEvent(app_ev) => match app_ev {
                AppEvent::UiMsg(raw) => {
                    handle_ui_msg(&raw, &mut state, &main_webview, &overlay_window, &overlay_webview, &tray, &proxy);
                }
                AppEvent::OverlayMsg(raw) => {
                    if let Ok(v) = serde_json::from_str::<serde_json::Value>(&raw) {
                        match v.get("type").and_then(|t| t.as_str()) {
                            Some("stop") => stop_listening(&mut state, &main_webview, &overlay_webview, &tray),
                            Some("cancel") => cancel_listening(&mut state, &main_webview, &overlay_window, &tray),
                            _ => {}
                        }
                    }
                }
                AppEvent::Ipc(cmd) => match cmd {
                    IpcCommand::Toggle => toggle_listening(&mut state, &main_webview, &overlay_window, &overlay_webview, &tray, &proxy),
                    IpcCommand::Start => start_listening(&mut state, &main_webview, &overlay_window, &overlay_webview, &tray, &proxy),
                    IpcCommand::Stop => stop_listening(&mut state, &main_webview, &overlay_webview, &tray),
                    IpcCommand::Cancel => cancel_listening(&mut state, &main_webview, &overlay_window, &tray),
                    IpcCommand::Show => {
                        main_window.set_visible(true);
                        main_window.set_focus();
                        push_state(&state, &main_webview);
                    }
                    IpcCommand::SetLang(l) => {
                        if let Some(m) = LanguageMode::from_str(&l) {
                            set_language(&mut state, m, &main_webview, &tray);
                        }
                    }
                    IpcCommand::Quit => {
                        shutdown_state(&mut state);
                        *control_flow = ControlFlow::Exit;
                    }
                },
                AppEvent::HotkeyPressed => {
                    toggle_listening(&mut state, &main_webview, &overlay_window, &overlay_webview, &tray, &proxy);
                }
                AppEvent::TrayMenu(id) => {
                    if id == tray.id_toggle {
                        toggle_listening(&mut state, &main_webview, &overlay_window, &overlay_webview, &tray, &proxy);
                    } else if id == tray.id_show {
                        main_window.set_visible(true);
                        main_window.set_focus();
                        push_state(&state, &main_webview);
                    } else if id == tray.id_lang_auto {
                        set_language(&mut state, LanguageMode::Auto, &main_webview, &tray);
                    } else if id == tray.id_lang_en {
                        set_language(&mut state, LanguageMode::En, &main_webview, &tray);
                    } else if id == tray.id_lang_mr {
                        set_language(&mut state, LanguageMode::Mr, &main_webview, &tray);
                    } else if id == tray.id_lang_hi {
                        set_language(&mut state, LanguageMode::Hi, &main_webview, &tray);
                    } else if id == tray.id_quit {
                        shutdown_state(&mut state);
                        *control_flow = ControlFlow::Exit;
                    }
                }
                AppEvent::DownloadProgress(p) => {
                    if let Ok(json) = serde_json::to_string(&p) {
                        let _ = main_webview.evaluate_script(&format!("window.__tinyasr && window.__tinyasr.setDownloadProgress({json});"));
                    }
                }
                AppEvent::DownloadFinished(res) => match res {
                    Ok(()) => {
                        state.phase = Phase::Loading;
                        push_state(&state, &main_webview);
                        spawn_load_engine(state.config.threads, state.config.use_paragraphs, proxy.clone());
                    }
                    Err(e) => {
                        state.phase = Phase::MissingModels;
                        push_state(&state, &main_webview);
                        show_error(&main_webview, &e);
                    }
                },
                AppEvent::EngineLoaded(res) => match res {
                    Ok(engine) => {
                        state.engine = Some(engine);
                        state.phase = Phase::Ready;
                        push_state(&state, &main_webview);
                    }
                    Err(e) => {
                        state.phase = Phase::MissingModels;
                        push_state(&state, &main_webview);
                        show_error(&main_webview, &e);
                    }
                },
                AppEvent::LevelTick => {
                    if state.phase == Phase::Listening {
                        let rms = state.rms.lock().map(|g| *g).unwrap_or(0.0);
                        let elapsed = state.listen_started.map(|t| t.elapsed().as_secs_f32()).unwrap_or(0.0);
                        if state.config.max_listen_sec > 0 && elapsed >= state.config.max_listen_sec as f32 {
                            let limit = state.config.max_listen_sec;
                            stop_listening(&mut state, &main_webview, &overlay_webview, &tray);
                            toast(&main_webview, &format!("Auto-stopped at {limit}s limit"));
                        } else {
                            let _ = main_webview.evaluate_script(&format!(
                                "window.__tinyasr && window.__tinyasr.setLevel({rms:.4}, {elapsed:.2});"
                            ));
                            let _ = overlay_webview.evaluate_script(&format!(
                                "window.__overlay && window.__overlay.level({rms:.4}, {elapsed:.2});"
                            ));
                        }
                    }
                }
                AppEvent::Session(ev) => match ev {
                    SessionEvent::DetectedLang { lang, prob: _ } => {
                        state.detected_lang = lang;
                        update_transcript(&main_webview, &state.transcript, &state.detected_lang, state.is_partial);
                        update_overlay(&overlay_webview, "listening", &state.transcript, &state.detected_lang, elapsed_sec(&state));
                    }
                    SessionEvent::Partial { text, lang } => {
                        if state.phase == Phase::Listening {
                            state.transcript = text;
                            state.is_partial = true;
                            state.detected_lang = lang;
                            update_transcript(&main_webview, &state.transcript, &state.detected_lang, true);
                            update_overlay(&overlay_webview, "listening", &state.transcript, &state.detected_lang, elapsed_sec(&state));
                        }
                    }
                    SessionEvent::AutoStop => {
                        if state.phase == Phase::Listening {
                            stop_listening(&mut state, &main_webview, &overlay_webview, &tray);
                        }
                    }
                    SessionEvent::Finished(res) => {
                        finish_listening(res, &mut state, &main_webview, &overlay_window, &overlay_webview, &tray, &proxy);
                    }
                },
                AppEvent::HideOverlay => {
                    if state.phase == Phase::Ready {
                        overlay_window.set_visible(false);
                    }
                }
            },
            _ => {}
        }
    });
}

fn handle_ui_msg(
    raw: &str,
    state: &mut AppState,
    main_wv: &wry::WebView,
    overlay_win: &Window,
    overlay_wv: &wry::WebView,
    tray: &TrayHandle,
    proxy: &EventLoopProxy<AppEvent>,
) {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(raw) else {
        return;
    };
    let Some(msg_type) = v.get("type").and_then(|t| t.as_str()) else {
        return;
    };

    match msg_type {
        "ui_ready" => {
            state.ui_ready = true;
            push_state(state, main_wv);
            if let Some(ref err) = state.hotkey_error {
                show_error(main_wv, err);
            }
        }
        "toggle" => toggle_listening(state, main_wv, overlay_win, overlay_wv, tray, proxy),
        "cancel" => cancel_listening(state, main_wv, overlay_win, tray),
        "set_language" => {
            if let Some(lang) = v.get("lang").and_then(|s| s.as_str()).and_then(LanguageMode::from_str) {
                set_language(state, lang, main_wv, tray);
            }
        }
        "download_models" => {
            if state.phase == Phase::Downloading {
                return;
            }
            let force = v.get("force").and_then(|b| b.as_bool()).unwrap_or(false);
            state.phase = Phase::Downloading;
            push_state(state, main_wv);
            let p = proxy.clone();
            thread::spawn(move || {
                let res = models::download_missing(force, |prog| {
                    let _ = p.send_event(AppEvent::DownloadProgress(prog));
                });
                let _ = p.send_event(AppEvent::DownloadFinished(res));
            });
        }
        "copy_text" => {
            if let Some(text) = v.get("text").and_then(|s| s.as_str()) {
                let _ = paste::copy_to_clipboard(text);
            }
        }
        "paste_text" => {
            if let Some(text) = v.get("text").and_then(|s| s.as_str()) {
                let target = state.target_window.clone();
                let restore = state.config.restore_clipboard;
                let space = state.config.append_trailing_space;
                let _ = paste::deliver_text(text, target, true, restore, space);
            }
        }
        "clear_transcript" => {
            state.transcript.clear();
            state.is_partial = false;
            push_state(state, main_wv);
        }
        "delete_history" => {
            if let Some(id) = v.get("id").and_then(|n| n.as_u64()) {
                state.history.retain(|h| h.id != id);
                if let Err(e) = config::save_history(&state.history) {
                    show_error(main_wv, &e);
                }
                push_state(state, main_wv);
            }
        }
        "clear_history" => {
            state.history.clear();
            if let Err(e) = config::save_history(&state.history) {
                show_error(main_wv, &e);
            }
            push_state(state, main_wv);
        }
        "export_history" => {
            if state.history.is_empty() {
                toast(main_wv, "No dictations to export");
                return;
            }
            let filename = v
                .get("filename")
                .and_then(|s| s.as_str())
                .unwrap_or("tinyasr-dictations.txt");
            let fallback_content;
            let content = match v.get("content").and_then(|s| s.as_str()) {
                Some(c) if !c.trim().is_empty() => c,
                _ => {
                    fallback_content = config::format_history_export(&state.history);
                    &fallback_content
                }
            };
            match config::write_export_file(filename, content) {
                Ok(path) => {
                    let path_str = path.display().to_string();
                    let count = state.history.len();
                    state.last_exported_path = Some(path);
                    let payload = serde_json::json!({
                        "path": path_str,
                        "count": count,
                    });
                    if let Ok(json) = serde_json::to_string(&payload) {
                        let safe = escape_js_json(json);
                        eval_script_logged(
                            main_wv,
                            "onExported",
                            &format!("window.__tinyasr && window.__tinyasr.onExported({safe});"),
                        );
                    }
                    toast(main_wv, &format!("Exported {count} dictation(s) to TXT"));
                }
                Err(e) => show_error(main_wv, &e),
            }
        }
        "open_exported" => {
            let reveal = v.get("reveal").and_then(|b| b.as_bool()).unwrap_or(false);
            if let Some(ref path) = state.last_exported_path {
                if let Err(e) = open_exported_path(path, reveal) {
                    show_error(main_wv, &e);
                }
            }
        }
        "refresh_devices" => {
            state.cached_devices = AudioCapture::list_input_devices();
            push_state(state, main_wv);
        }
        "update_config" => {
            if let Some(patch) = v.get("patch").and_then(|o| o.as_object()) {
                apply_config_patch(patch, state, main_wv, proxy);
            }
        }
        _ => {}
    }
}

fn apply_config_patch(
    patch: &serde_json::Map<String, serde_json::Value>,
    state: &mut AppState,
    main_wv: &wry::WebView,
    proxy: &EventLoopProxy<AppEvent>,
) {
    let mut reload_engine = false;

    if let Some(sc) = patch.get("shortcut").and_then(|v| v.as_str()) {
        let sc = sc.trim();
        if !sc.is_empty() {
            match state.hotkey.register(sc) {
                Ok(()) => {
                    state.config.shortcut = sc.to_string();
                    state.hotkey_error = None;
                    toast(main_wv, &format!("Shortcut updated to {sc}"));
                }
                Err(e) => {
                    state.hotkey_error = Some(e.clone());
                    show_error(main_wv, &e);
                }
            }
        }
    }
    if patch.contains_key("input_device") {
        state.config.input_device = patch
            .get("input_device")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string());
    }
    if let Some(v) = patch.get("auto_paste").and_then(|v| v.as_bool()) {
        state.config.auto_paste = v;
    }
    if let Some(v) = patch.get("restore_clipboard").and_then(|v| v.as_bool()) {
        state.config.restore_clipboard = v;
    }
    if let Some(v) = patch.get("append_trailing_space").and_then(|v| v.as_bool()) {
        state.config.append_trailing_space = v;
    }
    if let Some(v) = patch.get("show_overlay").and_then(|v| v.as_bool()) {
        state.config.show_overlay = v;
    }
    if let Some(v) = patch.get("minimize_to_tray_on_close").and_then(|v| v.as_bool()) {
        state.config.minimize_to_tray_on_close = v;
    }
    if let Some(v) = patch.get("auto_stop_silence_sec").and_then(|v| v.as_f64()) {
        state.config.auto_stop_silence_sec = (v as f32).clamp(0.0, 10.0);
    }
    if let Some(v) = patch.get("max_listen_sec").and_then(|v| v.as_u64()) {
        state.config.max_listen_sec = (v as u32).min(3600);
    }
    if let Some(v) = patch.get("beam_width").and_then(|v| v.as_u64()) {
        state.config.beam_width = (v as usize).clamp(1, 8);
    }
    if let Some(v) = patch.get("context_bias").and_then(|v| v.as_str()) {
        state.config.context_bias = v.to_string();
    }
    if let Some(v) = patch.get("theme").and_then(|v| v.as_str()) {
        state.config.theme = v.to_string();
    }
    if let Some(v) = patch.get("use_paragraphs").and_then(|v| v.as_bool())
        && v != state.config.use_paragraphs
    {
        state.config.use_paragraphs = v;
        reload_engine = models::all_required_present() && state.phase == Phase::Ready;
    }

    config::save_config(&state.config);
    push_state(state, main_wv);

    if reload_engine {
        state.phase = Phase::Loading;
        push_state(state, main_wv);
        spawn_load_engine(state.config.threads, state.config.use_paragraphs, proxy.clone());
    }
}

fn set_language(state: &mut AppState, mode: LanguageMode, main_wv: &wry::WebView, tray: &TrayHandle) {
    state.config.language = mode;
    if mode != LanguageMode::Auto {
        state.detected_lang = mode.as_str().to_string();
    }
    config::save_config(&state.config);
    tray.set_language(mode);
    push_state(state, main_wv);
}

fn toggle_listening(
    state: &mut AppState,
    main_wv: &wry::WebView,
    overlay_win: &Window,
    overlay_wv: &wry::WebView,
    tray: &TrayHandle,
    proxy: &EventLoopProxy<AppEvent>,
) {
    match state.phase {
        Phase::Ready => start_listening(state, main_wv, overlay_win, overlay_wv, tray, proxy),
        Phase::Listening => stop_listening(state, main_wv, overlay_wv, tray),
        Phase::MissingModels => {
            show_error(main_wv, "Please download the speech models first.");
        }
        _ => {}
    }
}

fn start_listening(
    state: &mut AppState,
    main_wv: &wry::WebView,
    overlay_win: &Window,
    overlay_wv: &wry::WebView,
    tray: &TrayHandle,
    proxy: &EventLoopProxy<AppEvent>,
) {
    if state.phase != Phase::Ready {
        return;
    }
    let Some(engine) = state.engine.clone() else {
        return;
    };

    // Remember the currently focused window BEFORE showing the overlay pill.
    state.target_window = paste::capture_active_window();

    let (worker_tx, worker_rx) = mpsc::channel::<WorkerMsg>();
    let (sample_tx, sample_rx) = mpsc::channel::<Vec<f32>>();

    // Bridge cpal audio callback samples into WorkerMsg::Samples.
    let wtx_bridge = worker_tx.clone();
    thread::spawn(move || {
        while let Ok(samples) = sample_rx.recv() {
            if wtx_bridge.send(WorkerMsg::Samples(samples)).is_err() {
                break;
            }
        }
    });

    if let Ok(mut g) = state.rms.lock() {
        *g = 0.0;
    }

    let capture = match AudioCapture::start(
        state.config.input_device.as_deref(),
        sample_tx,
        state.rms.clone(),
    ) {
        Ok(c) => c,
        Err(e) => {
            show_error(main_wv, &e);
            return;
        }
    };

    let mode = state.config.language;
    let fallback_lang = state.config.last_detected_lang.clone();
    let beam = state.config.beam_width;
    let silence_sec = state.config.auto_stop_silence_sec;
    let max_listen_sec = state.config.max_listen_sec;
    let bias = state.config.context_bias.clone();
    let p_worker = proxy.clone();

    thread::spawn(move || {
        run_transcription_worker(
            engine,
            worker_rx,
            mode,
            fallback_lang,
            beam,
            silence_sec,
            max_listen_sec,
            bias,
            p_worker,
        );
    });

    let tick_stop = Arc::new(AtomicBool::new(false));
    {
        let stop = tick_stop.clone();
        let p = proxy.clone();
        thread::spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                thread::sleep(Duration::from_millis(75));
                if stop.load(Ordering::Relaxed) {
                    break;
                }
                let _ = p.send_event(AppEvent::LevelTick);
            }
        });
    }

    state.audio = Some(capture);
    state.worker_tx = Some(worker_tx);
    state.tick_stop = Some(tick_stop);
    state.listen_started = Some(Instant::now());
    state.phase = Phase::Listening;
    state.transcript.clear();
    state.is_partial = true;
    state.detected_lang = match mode {
        LanguageMode::Auto => state.config.last_detected_lang.clone(),
        m => m.as_str().to_string(),
    };
    state.overlay_hide_gen = state.overlay_hide_gen.wrapping_add(1);

    tray.set_listening(true);
    push_state(state, main_wv);

    if state.config.show_overlay {
        position_overlay(overlay_win);
        let badge = match mode {
            LanguageMode::Auto => "auto",
            m => m.as_str(),
        };
        update_overlay(overlay_wv, "listening", "", badge, 0.0);
        overlay_win.set_visible(true);
    }
}

fn stop_listening(
    state: &mut AppState,
    main_wv: &wry::WebView,
    overlay_wv: &wry::WebView,
    tray: &TrayHandle,
) {
    if state.phase != Phase::Listening {
        return;
    }
    if let Some(stop) = state.tick_stop.take() {
        stop.store(true, Ordering::Relaxed);
    }
    if let Some(audio) = state.audio.take() {
        audio.stop();
    }
    if let Some(tx) = state.worker_tx.take() {
        let _ = tx.send(WorkerMsg::Stop);
    }
    state.phase = Phase::Processing;
    tray.set_listening(false);
    push_state(state, main_wv);
    update_overlay(overlay_wv, "processing", "Transcribing…", &state.detected_lang, elapsed_sec(state));
}

fn cancel_listening(
    state: &mut AppState,
    main_wv: &wry::WebView,
    overlay_win: &Window,
    tray: &TrayHandle,
) {
    if state.phase != Phase::Listening {
        return;
    }
    if let Some(stop) = state.tick_stop.take() {
        stop.store(true, Ordering::Relaxed);
    }
    if let Some(audio) = state.audio.take() {
        audio.stop();
    }
    if let Some(tx) = state.worker_tx.take() {
        let _ = tx.send(WorkerMsg::Cancel);
    }
    state.phase = Phase::Ready;
    state.transcript.clear();
    state.is_partial = false;
    state.listen_started = None;
    tray.set_listening(false);
    overlay_win.set_visible(false);
    push_state(state, main_wv);
}

fn finish_listening(
    res: Result<TranscriptResult, String>,
    state: &mut AppState,
    main_wv: &wry::WebView,
    overlay_win: &Window,
    overlay_wv: &wry::WebView,
    tray: &TrayHandle,
    proxy: &EventLoopProxy<AppEvent>,
) {
    if let Some(stop) = state.tick_stop.take() {
        stop.store(true, Ordering::Relaxed);
    }
    if let Some(audio) = state.audio.take() {
        audio.stop();
    }
    state.worker_tx = None;
    state.listen_started = None;
    state.phase = Phase::Ready;
    tray.set_listening(false);

    match res {
        Ok(result) => {
            state.detected_lang = result.lang.clone();
            if state.config.language == LanguageMode::Auto {
                state.config.last_detected_lang = result.lang.clone();
                config::save_config(&state.config);
            }

            if result.text.trim().is_empty() {
                state.transcript.clear();
                state.is_partial = false;
                overlay_win.set_visible(false);
                push_state(state, main_wv);
                toast(main_wv, "No speech detected");
                return;
            }

            state.transcript = result.text.clone();
            state.is_partial = false;

            let pasted = match paste::deliver_text(
                &result.text,
                state.target_window.clone(),
                state.config.auto_paste,
                state.config.restore_clipboard,
                state.config.append_trailing_space,
            ) {
                Ok(p) => p,
                Err(e) => {
                    show_error(main_wv, &e);
                    false
                }
            };

            let entry = HistoryEntry {
                id: state.next_hist_id,
                timestamp: config::now_unix(),
                lang: result.lang.clone(),
                text: result.text.clone(),
                duration_sec: result.duration_sec,
                pasted,
                confidence: result.confidence,
            };
            state.next_hist_id += 1;
            state.history.insert(0, entry);
            state.history.truncate(state.config.max_history);
            if let Err(e) = config::save_history(&state.history) {
                show_error(main_wv, &e);
            }

            push_state(state, main_wv);

            let confirm = if pasted {
                "Pasted ✓"
            } else {
                "Copied ✓"
            };
            if state.config.show_overlay {
                update_overlay(overlay_wv, "done", confirm, &result.lang, 0.0);
                schedule_hide_overlay(state, proxy);
            }
            toast(main_wv, confirm);
        }
        Err(e) => {
            overlay_win.set_visible(false);
            push_state(state, main_wv);
            show_error(main_wv, &e);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn run_transcription_worker(
    engine: Arc<AsrEngine>,
    rx: mpsc::Receiver<WorkerMsg>,
    mode: LanguageMode,
    fallback_lang: String,
    beam: usize,
    auto_stop_silence_sec: f32,
    max_listen_sec: u32,
    context_bias: String,
    proxy: EventLoopProxy<AppEvent>,
) {
    let max_samples = (max_listen_sec > 0).then(|| (max_listen_sec as usize) * (SAMPLE_RATE as usize));
    let mut pcm: Vec<f32> = Vec::with_capacity(SAMPLE_RATE as usize * 15);
    let mut vad_state = engine.new_vad_state();
    let mut vad_pending: Vec<f32> = Vec::with_capacity(512);
    let mut speech_samples: usize = 0;
    let mut silence_since_speech: usize = 0;
    let mut auto_stop_sent = false;

    let initial_lang = match mode {
        LanguageMode::Auto => normalize_lang(&fallback_lang).to_string(),
        m => m.as_str().to_string(),
    };
    let mut locked_lang: Option<String> = match mode {
        LanguageMode::Auto => None,
        m => Some(m.as_str().to_string()),
    };
    let mut locked_prob: Option<f32> = None;
    let mut lid_stage: usize = 0;

    // Start streaming session immediately (even in Auto mode, using the last detected
    // language) so the user sees live words right away; tinylid seamlessly rebuilds it
    // if a different language is detected.
    let mut active_session_lang = initial_lang.clone();
    let mut session = engine.start_session(&active_session_lang, beam, &context_bias).ok();
    let mut committed: Vec<Word> = Vec::new();
    let mut partial: Vec<Word> = Vec::new();
    let mut last_partial_emit = Instant::now();
    let mut last_preview_text = String::new();

    let mut canceled = false;

    while let Ok(msg) = rx.recv() {
        match msg {
            WorkerMsg::Cancel => {
                canceled = true;
                break;
            }
            WorkerMsg::Stop => {
                break;
            }
            WorkerMsg::Samples(chunk) => {
                if chunk.is_empty() {
                    continue;
                }
                if auto_stop_sent {
                    continue;
                }
                if let Some(cap) = max_samples {
                    if pcm.len() >= cap {
                        auto_stop_sent = true;
                        let _ = proxy.send_event(AppEvent::Session(SessionEvent::AutoStop));
                        continue;
                    }
                    let remain = cap - pcm.len();
                    let take = chunk.len().min(remain);
                    pcm.extend_from_slice(&chunk[..take]);
                } else {
                    pcm.extend_from_slice(&chunk);
                }

                // Silero VAD expects 512-sample chunks at 16 kHz.
                vad_pending.extend_from_slice(&chunk);
                while vad_pending.len() >= 512 {
                    let frame: Vec<f32> = vad_pending.drain(..512).collect();
                    let prob = engine.vad_chunk(&mut vad_state, &frame);
                    if prob >= 0.5 {
                        speech_samples += 512;
                        silence_since_speech = 0;
                    } else if speech_samples > 0 {
                        silence_since_speech += 512;
                    }
                }

                let speech_sec = speech_samples as f32 / SAMPLE_RATE as f32;
                let silence_sec = silence_since_speech as f32 / SAMPLE_RATE as f32;

                let mut rebuilt_session = false;

                // Auto-detect language in Auto mode at progressive speech checkpoints.
                if mode == LanguageMode::Auto && lid_stage < LID_AT.len() {
                    let (target_sec, min_prob) = LID_AT[lid_stage];
                    if speech_sec >= target_sec {
                        lid_stage += 1;
                        if let Some((det_lang, prob)) = engine.detect_language(&pcm) {
                            let should_lock = locked_lang.is_none() && prob >= min_prob;
                            let should_switch = locked_lang
                                .as_deref()
                                .map(|cur| cur != det_lang && prob >= min_prob && prob > locked_prob.unwrap_or(0.0) + 0.08)
                                .unwrap_or(false);
                            if should_lock || should_switch {
                                locked_lang = Some(det_lang.clone());
                                locked_prob = Some(prob);
                                let _ = proxy.send_event(AppEvent::Session(SessionEvent::DetectedLang {
                                    lang: det_lang.clone(),
                                    prob,
                                }));
                                if det_lang != active_session_lang {
                                    active_session_lang = det_lang.clone();
                                    committed.clear();
                                    partial.clear();
                                    last_preview_text.clear();
                                    session = engine.start_session(&active_session_lang, beam, &context_bias).ok();
                                    if let Some(ref mut s) = session {
                                        let events = s.push(&pcm);
                                        apply_session_events(&mut committed, &mut partial, events);
                                    }
                                    rebuilt_session = true;
                                }
                            }
                        }
                    }
                }

                // Always push new audio into the streaming session (previously skipped in Auto mode!).
                if !rebuilt_session
                    && let Some(ref mut s) = session
                {
                    let events = s.push(&chunk);
                    apply_session_events(&mut committed, &mut partial, events);
                }

                // Emit live streaming preview throttled to ~10 Hz.
                if last_partial_emit.elapsed() >= Duration::from_millis(100) {
                    let mut all = committed.clone();
                    all.extend(partial.iter().cloned());
                    let preview = format_words(&all);
                    if !preview.is_empty() && preview != last_preview_text {
                        last_preview_text = preview.clone();
                        last_partial_emit = Instant::now();
                        let display_lang = locked_lang.clone().unwrap_or_else(|| active_session_lang.clone());
                        let _ = proxy.send_event(AppEvent::Session(SessionEvent::Partial {
                            text: preview,
                            lang: display_lang,
                        }));
                    }
                }

                // Auto-stop on:
                // 1) hard max listening duration (e.g. 60s),
                // 2) post-speech silence after user has spoken, or
                // 3) 12s with no speech detected at all (prevents mic staying open if triggered silently).
                let total_audio_sec = pcm.len() as f32 / SAMPLE_RATE as f32;
                let hit_max = max_samples.is_some_and(|cap| pcm.len() >= cap);
                let hit_post_speech_silence = auto_stop_silence_sec > 0.0
                    && speech_sec >= 0.45
                    && silence_sec >= auto_stop_silence_sec;
                let hit_no_speech_timeout = auto_stop_silence_sec > 0.0
                    && speech_sec < 0.45
                    && total_audio_sec >= 12.0;

                if !auto_stop_sent && (hit_max || hit_post_speech_silence || hit_no_speech_timeout) {
                    auto_stop_sent = true;
                    let _ = proxy.send_event(AppEvent::Session(SessionEvent::AutoStop));
                }
            }
        }
    }

    if canceled {
        return;
    }

    // Drop streaming session before full-context second pass.
    drop(session);

    let duration_sec = pcm.len() as f32 / SAMPLE_RATE as f32;
    let speech_sec = speech_samples as f32 / SAMPLE_RATE as f32;

    if pcm.len() < (SAMPLE_RATE as usize) / 5 || speech_sec < 0.12 {
        let _ = proxy.send_event(AppEvent::Session(SessionEvent::Finished(Ok(TranscriptResult {
            lang: locked_lang.unwrap_or_else(|| active_session_lang.clone()),
            text: String::new(),
            confidence: locked_prob,
            duration_sec,
        }))));
        return;
    }

    let (final_lang, confidence) = match mode {
        LanguageMode::Auto => match engine.detect_language(&pcm) {
            Some((l, p)) if p >= LID_MOVE => (l, Some(p)),
            Some((l, p)) => {
                if let Some(prev) = locked_lang {
                    (prev, locked_prob.or(Some(p)))
                } else {
                    (l, Some(p))
                }
            }
            None => (
                locked_lang.unwrap_or_else(|| active_session_lang.clone()),
                locked_prob,
            ),
        },
        m => (m.as_str().to_string(), None),
    };

    let result = engine
        .run_full_pass(&pcm, &final_lang, beam, &context_bias)
        .map(|text| {
            let final_text = if text.trim().is_empty() && !last_preview_text.trim().is_empty() {
                last_preview_text
            } else {
                text
            };
            TranscriptResult {
                lang: final_lang,
                text: final_text,
                confidence,
                duration_sec,
            }
        });

    let _ = proxy.send_event(AppEvent::Session(SessionEvent::Finished(result)));
}

fn spawn_load_engine(threads: usize, use_paragraphs: bool, proxy: EventLoopProxy<AppEvent>) {
    thread::spawn(move || {
        let res = AsrEngine::load(threads, use_paragraphs);
        let _ = proxy.send_event(AppEvent::EngineLoaded(res));
    });
}

fn eval_script_logged(wv: &wry::WebView, label: &str, script: &str) {
    if let Err(e) = wv.evaluate_script(script) {
        eprintln!("WebView eval_script ({label}) failed: {e}");
    }
}

fn escape_js_json(json: String) -> String {
    json.replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029")
}

fn push_state(state: &AppState, main_wv: &wry::WebView) {
    if !state.ui_ready {
        return;
    }
    let snap = UiStateSnapshot {
        phase: state.phase,
        language: state.config.language.as_str(),
        detected_lang: &state.detected_lang,
        transcript: &state.transcript,
        is_partial: state.is_partial,
        elapsed_sec: elapsed_sec(state),
        config: &state.config,
        history: &state.history,
        models: models::status_all(),
        models_dir: config::models_dir().display().to_string(),
        devices: &state.cached_devices,
        wayland: state.wayland,
        hotkey_ok: state.hotkey.is_supported() && state.hotkey_error.is_none(),
        hotkey_error: state.hotkey_error.as_deref(),
    };
    match serde_json::to_string(&snap) {
        Ok(json) => {
            let safe = escape_js_json(json);
            eval_script_logged(
                main_wv,
                "setState",
                &format!("window.__tinyasr && window.__tinyasr.setState({safe});"),
            );
        }
        Err(e) => eprintln!("Failed to serialize UI state: {e}"),
    }
}

fn update_transcript(main_wv: &wry::WebView, text: &str, lang: &str, is_partial: bool) {
    let payload = serde_json::json!({
        "transcript": text,
        "detected_lang": lang,
        "is_partial": is_partial,
    });
    if let Ok(json) = serde_json::to_string(&payload) {
        let safe = escape_js_json(json);
        eval_script_logged(
            main_wv,
            "setTranscript",
            &format!("window.__tinyasr && window.__tinyasr.setTranscript({safe});"),
        );
    }
}

fn update_overlay(overlay_wv: &wry::WebView, phase: &str, text: &str, lang: &str, elapsed: f32) {
    let payload = serde_json::json!({
        "phase": phase,
        "text": text,
        "lang": lang,
        "elapsed": elapsed,
    });
    if let Ok(json) = serde_json::to_string(&payload) {
        let safe = escape_js_json(json);
        eval_script_logged(
            overlay_wv,
            "overlay.update",
            &format!("window.__overlay && window.__overlay.update({safe});"),
        );
    }
}

fn schedule_hide_overlay(state: &mut AppState, proxy: &EventLoopProxy<AppEvent>) {
    state.overlay_hide_gen = state.overlay_hide_gen.wrapping_add(1);
    let p = proxy.clone();
    thread::spawn(move || {
        thread::sleep(Duration::from_millis(1400));
        let _ = p.send_event(AppEvent::HideOverlay);
    });
}

fn position_overlay(overlay_win: &Window) {
    if let Some(monitor) = overlay_win.current_monitor().or_else(|| overlay_win.primary_monitor()) {
        let scale = monitor.scale_factor();
        let size = monitor.size();
        let pos = monitor.position();
        let win_w = (380.0 * scale) as i32;
        let win_h = (64.0 * scale) as i32;
        let x = pos.x + ((size.width as i32 - win_w) / 2);
        let y = pos.y + size.height as i32 - win_h - (68.0 * scale) as i32;
        overlay_win.set_outer_position(tao::dpi::PhysicalPosition::new(x, y));
    } else {
        overlay_win.set_outer_position(LogicalPosition::new(400.0, 620.0));
    }
}

fn show_error(main_wv: &wry::WebView, msg: &str) {
    if let Ok(json) = serde_json::to_string(msg) {
        let _ = main_wv.evaluate_script(&format!("window.__tinyasr && window.__tinyasr.showError({json});"));
    }
}

fn toast(main_wv: &wry::WebView, msg: &str) {
    if let Ok(json) = serde_json::to_string(msg) {
        let _ = main_wv.evaluate_script(&format!("window.__tinyasr && window.__tinyasr.toast({json});"));
    }
}

fn elapsed_sec(state: &AppState) -> f32 {
    state.listen_started.map(|t| t.elapsed().as_secs_f32()).unwrap_or(0.0)
}

fn shutdown_state(state: &mut AppState) {
    if let Some(stop) = state.tick_stop.take() {
        stop.store(true, Ordering::Relaxed);
    }
    if let Some(audio) = state.audio.take() {
        audio.stop();
    }
    if let Some(tx) = state.worker_tx.take() {
        let _ = tx.send(WorkerMsg::Cancel);
    }
    state.hotkey.unregister();
    #[cfg(unix)]
    let _ = std::fs::remove_file(config::ipc_socket_path());
}

fn build_webview(builder: WebViewBuilder<'_>, window: &Window, name: &str) -> wry::WebView {
    #[cfg(target_os = "linux")]
    {
        use tao::platform::unix::WindowExtUnix;
        use wry::WebViewBuilderExtUnix;
        let vbox = window
            .default_vbox()
            .unwrap_or_else(|| panic!("GTK default_vbox unavailable for {name} window"));
        builder
            .build_gtk(vbox)
            .unwrap_or_else(|e| panic!("Failed to create {name} webview: {e}"))
    }
    #[cfg(not(target_os = "linux"))]
    {
        builder
            .build(window)
            .unwrap_or_else(|e| panic!("Failed to create {name} webview: {e}"))
    }
}

fn open_exported_path(path: &std::path::Path, reveal: bool) -> Result<(), String> {
    if !path.exists() {
        return Err(format!("Exported file not found: {}", path.display()));
    }
    #[cfg(target_os = "windows")]
    {
        if reveal {
            std::process::Command::new("explorer.exe")
                .arg(format!("/select,{}", path.display()))
                .spawn()
                .map_err(|e| format!("Failed to open Explorer: {e}"))?;
        } else {
            std::process::Command::new("cmd.exe")
                .args(["/C", "start", "", &path.display().to_string()])
                .spawn()
                .map_err(|e| format!("Failed to open file: {e}"))?;
        }
        return Ok(());
    }
    #[cfg(target_os = "macos")]
    {
        let mut cmd = std::process::Command::new("open");
        if reveal {
            cmd.arg("-R");
        }
        cmd.arg(path)
            .spawn()
            .map_err(|e| format!("Failed to open file: {e}"))?;
        return Ok(());
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let target = if reveal {
            path.parent().unwrap_or(path)
        } else {
            path
        };
        std::process::Command::new("xdg-open")
            .arg(target)
            .spawn()
            .map_err(|e| format!("Failed to open path: {e}"))?;
        Ok(())
    }
}
