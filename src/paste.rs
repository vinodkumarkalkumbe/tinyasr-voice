use arboard::Clipboard;
use std::process::{Command, Stdio};
use std::thread;
use std::time::Duration;

#[cfg(target_os = "linux")]
pub fn capture_active_window() -> Option<String> {
    if which_exists("xdotool") {
        let out = Command::new("xdotool").arg("getactivewindow").output().ok()?;
        if out.status.success() {
            let id = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !id.is_empty() {
                return Some(id);
            }
        }
    }
    None
}

#[cfg(not(target_os = "linux"))]
pub fn capture_active_window() -> Option<String> {
    None
}

pub fn copy_to_clipboard(text: &str) -> Result<(), String> {
    if let Ok(mut cb) = Clipboard::new()
        && cb.set_text(text.to_string()).is_ok()
    {
        return Ok(());
    }
    #[cfg(target_os = "linux")]
    {
        if which_exists("wl-copy")
            && let Ok(mut child) = Command::new("wl-copy").stdin(Stdio::piped()).spawn()
        {
            if let Some(mut stdin) = child.stdin.take() {
                use std::io::Write;
                let _ = stdin.write_all(text.as_bytes());
            }
            if child.wait().map(|s| s.success()).unwrap_or(false) {
                return Ok(());
            }
        }
        if which_exists("xclip")
            && let Ok(mut child) = Command::new("xclip")
                .args(["-selection", "clipboard"])
                .stdin(Stdio::piped())
                .spawn()
        {
            if let Some(mut stdin) = child.stdin.take() {
                use std::io::Write;
                let _ = stdin.write_all(text.as_bytes());
            }
            if child.wait().map(|s| s.success()).unwrap_or(false) {
                return Ok(());
            }
        }
    }
    Err("Failed to copy text to clipboard".to_string())
}

/// Copies `text` to clipboard and triggers paste into the active control.
/// Returns `Ok(true)` if paste keystroke was simulated, `Ok(false)` if only copied.
pub fn deliver_text(
    text: &str,
    target_window: Option<String>,
    auto_paste: bool,
    restore_clipboard: bool,
    append_space: bool,
) -> Result<bool, String> {
    if text.is_empty() {
        return Ok(false);
    }

    let payload = if append_space && !text.ends_with([' ', '\n']) {
        format!("{text} ")
    } else {
        text.to_string()
    };

    if !auto_paste {
        copy_to_clipboard(text)?;
        return Ok(false);
    }

    // Read previous clipboard only if we plan to restore it after paste.
    let previous = if restore_clipboard {
        Clipboard::new().ok().and_then(|mut c| c.get_text().ok())
    } else {
        None
    };

    // Keep the clipboard handle alive on a worker thread so X11 selections remain valid
    // while the target control reads the paste event.
    let cb_holder = Clipboard::new().ok();
    let mut set_ok = false;
    let mut cb_opt = cb_holder;
    if let Some(ref mut cb) = cb_opt {
        set_ok = cb.set_text(payload.clone()).is_ok();
    }
    if !set_ok {
        copy_to_clipboard(&payload)?;
    }

    // Small settle delay so target app sees updated clipboard and hotkey modifiers are released.
    thread::sleep(Duration::from_millis(90));

    let pasted = simulate_paste(target_window.as_deref());

    if pasted && restore_clipboard && previous.is_some() {
        thread::spawn(move || {
            let _keep_alive = cb_opt;
            thread::sleep(Duration::from_millis(500));
            if let Some(prev) = previous {
                let _ = copy_to_clipboard(&prev);
            }
        });
    } else if pasted && cb_opt.is_some() {
        thread::spawn(move || {
            let _keep_alive = cb_opt;
            thread::sleep(Duration::from_millis(1200));
        });
    }

    Ok(pasted)
}

#[cfg(target_os = "linux")]
fn simulate_paste(target_window: Option<&str>) -> bool {
    let wayland = crate::hotkey::is_wayland();

    if wayland {
        if which_exists("wtype") {
            let ok = Command::new("wtype")
                .args(["-M", "ctrl", "-k", "v", "-m", "ctrl"])
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
            if ok {
                return true;
            }
        }
        if which_exists("ydotool") {
            // Linux keycodes: LEFTCTRL = 29, V = 47
            let ok = Command::new("ydotool")
                .args(["key", "29:1", "47:1", "47:0", "29:0"])
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
            if ok {
                return true;
            }
        }
    }

    if which_exists("xdotool") {
        let mut win_for_class = target_window.map(|s| s.to_string());
        if let Some(wid) = target_window {
            let cur = capture_active_window();
            if cur.as_deref() != Some(wid) {
                let _ = Command::new("xdotool")
                    .args(["windowactivate", "--sync", wid])
                    .status();
                thread::sleep(Duration::from_millis(60));
            }
        } else {
            win_for_class = capture_active_window();
        }

        let combo = if is_terminal_window(win_for_class.as_deref()) {
            "ctrl+shift+v"
        } else {
            "ctrl+v"
        };

        let ok = Command::new("xdotool")
            .args(["key", "--clearmodifiers", combo])
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if ok {
            return true;
        }
    }

    false
}

#[cfg(target_os = "linux")]
fn is_terminal_window(win_id: Option<&str>) -> bool {
    let Some(wid) = win_id else {
        return false;
    };
    let out = Command::new("xdotool")
        .args(["getwindowclassname", wid])
        .output()
        .ok();
    let Some(out) = out else {
        return false;
    };
    if !out.status.success() {
        return false;
    }
    let class = String::from_utf8_lossy(&out.stdout).to_ascii_lowercase();
    const TERMINALS: &[&str] = &[
        "gnome-terminal",
        "kitty",
        "alacritty",
        "konsole",
        "xterm",
        "terminator",
        "wezterm",
        "tilix",
        "foot",
        "xfce4-terminal",
        "urxvt",
        "ghostty",
        "mate-terminal",
        "qterminal",
    ];
    TERMINALS.iter().any(|t| class.contains(t))
}

#[cfg(not(target_os = "linux"))]
fn simulate_paste(_target_window: Option<&str>) -> bool {
    use enigo::{Direction, Enigo, Key, Keyboard, Settings};
    let Ok(mut enigo) = Enigo::new(&Settings::default()) else {
        return false;
    };

    // Release stray modifiers in case the user is still releasing the global shortcut (e.g. Ctrl+Shift+Space).
    let _ = enigo.key(Key::Shift, Direction::Release);
    let _ = enigo.key(Key::Alt, Direction::Release);

    #[cfg(target_os = "macos")]
    let (modifier, v_key) = (Key::Meta, Key::Unicode('v'));
    #[cfg(target_os = "windows")]
    let (modifier, v_key) = (Key::Control, Key::V);
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let (modifier, v_key) = (Key::Control, Key::Unicode('v'));

    let ok1 = enigo.key(modifier, Direction::Press).is_ok();
    thread::sleep(Duration::from_millis(15));
    let ok2 = enigo.key(v_key, Direction::Click).is_ok();
    thread::sleep(Duration::from_millis(15));
    let _ = enigo.key(modifier, Direction::Release);
    ok1 && ok2
}

#[cfg(target_os = "linux")]
fn which_exists(bin: &str) -> bool {
    Command::new("which")
        .arg(bin)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}
