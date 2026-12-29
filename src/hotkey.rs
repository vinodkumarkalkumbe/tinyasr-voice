use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use global_hotkey::GlobalHotKeyManager;

pub struct HotkeyHandle {
    manager: Option<GlobalHotKeyManager>,
    current: Option<HotKey>,
}

impl HotkeyHandle {
    pub fn new() -> Self {
        let manager = GlobalHotKeyManager::new()
            .map_err(|e| eprintln!("Global hotkey manager unavailable: {e}"))
            .ok();
        Self {
            manager,
            current: None,
        }
    }

    pub fn is_supported(&self) -> bool {
        self.manager.is_some()
    }

    #[allow(dead_code)]
    pub fn current_id(&self) -> Option<u32> {
        self.current.map(|h| h.id())
    }

    pub fn register(&mut self, shortcut: &str) -> Result<(), String> {
        let Some(ref manager) = self.manager else {
            return Err("Global hotkeys unavailable on this display server. Bind `tinyasr-voice --toggle` in your OS keyboard settings.".to_string());
        };
        let hk = parse_shortcut(shortcut)?;
        if let Some(old) = self.current.take() {
            let _ = manager.unregister(old);
        }
        manager
            .register(hk)
            .map_err(|e| format!("Could not register shortcut '{shortcut}': {e}"))?;
        self.current = Some(hk);
        Ok(())
    }

    pub fn unregister(&mut self) {
        if let (Some(manager), Some(old)) = (&self.manager, self.current.take()) {
            let _ = manager.unregister(old);
        }
    }
}

impl Drop for HotkeyHandle {
    fn drop(&mut self) {
        self.unregister();
    }
}

pub fn parse_shortcut(spec: &str) -> Result<HotKey, String> {
    let mut mods = Modifiers::empty();
    let mut key: Option<Code> = None;

    for raw_part in spec.split('+') {
        let part = raw_part.trim().to_ascii_lowercase();
        match part.as_str() {
            "ctrl" | "control" => mods |= Modifiers::CONTROL,
            "shift" => mods |= Modifiers::SHIFT,
            "alt" | "option" => mods |= Modifiers::ALT,
            "super" | "meta" | "cmd" | "win" => mods |= Modifiers::SUPER,
            other => {
                if key.is_some() {
                    return Err(format!("Multiple keys in shortcut '{spec}'"));
                }
                key = Some(parse_key_code(other)?);
            }
        }
    }

    let code = key.ok_or_else(|| format!("Shortcut '{spec}' is missing a main key"))?;
    let mods_opt = if mods.is_empty() { None } else { Some(mods) };
    Ok(HotKey::new(mods_opt, code))
}

fn parse_key_code(k: &str) -> Result<Code, String> {
    Ok(match k {
        "space" => Code::Space,
        "enter" | "return" => Code::Enter,
        "tab" => Code::Tab,
        "escape" | "esc" => Code::Escape,
        "backspace" => Code::Backspace,
        "insert" | "ins" => Code::Insert,
        "f1" => Code::F1,
        "f2" => Code::F2,
        "f3" => Code::F3,
        "f4" => Code::F4,
        "f5" => Code::F5,
        "f6" => Code::F6,
        "f7" => Code::F7,
        "f8" => Code::F8,
        "f9" => Code::F9,
        "f10" => Code::F10,
        "f11" => Code::F11,
        "f12" => Code::F12,
        "a" => Code::KeyA,
        "b" => Code::KeyB,
        "c" => Code::KeyC,
        "d" => Code::KeyD,
        "e" => Code::KeyE,
        "f" => Code::KeyF,
        "g" => Code::KeyG,
        "h" => Code::KeyH,
        "i" => Code::KeyI,
        "j" => Code::KeyJ,
        "k" => Code::KeyK,
        "l" => Code::KeyL,
        "m" => Code::KeyM,
        "n" => Code::KeyN,
        "o" => Code::KeyO,
        "p" => Code::KeyP,
        "q" => Code::KeyQ,
        "r" => Code::KeyR,
        "s" => Code::KeyS,
        "t" => Code::KeyT,
        "u" => Code::KeyU,
        "v" => Code::KeyV,
        "w" => Code::KeyW,
        "x" => Code::KeyX,
        "y" => Code::KeyY,
        "z" => Code::KeyZ,
        "0" => Code::Digit0,
        "1" => Code::Digit1,
        "2" => Code::Digit2,
        "3" => Code::Digit3,
        "4" => Code::Digit4,
        "5" => Code::Digit5,
        "6" => Code::Digit6,
        "7" => Code::Digit7,
        "8" => Code::Digit8,
        "9" => Code::Digit9,
        "/" | "slash" => Code::Slash,
        ";" | "semicolon" => Code::Semicolon,
        "." | "period" => Code::Period,
        "," | "comma" => Code::Comma,
        "`" | "backquote" => Code::Backquote,
        other => return Err(format!("Unsupported key '{other}' in shortcut")),
    })
}

pub fn is_wayland() -> bool {
    #[cfg(target_os = "linux")]
    {
        std::env::var("XDG_SESSION_TYPE")
            .map(|v| v.eq_ignore_ascii_case("wayland"))
            .unwrap_or(false)
            || std::env::var("WAYLAND_DISPLAY").map(|v| !v.is_empty()).unwrap_or(false)
    }
    #[cfg(not(target_os = "linux"))]
    {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_shortcuts() {
        assert!(parse_shortcut("Ctrl+Shift+Space").is_ok());
        assert!(parse_shortcut("Alt+Space").is_ok());
        assert!(parse_shortcut("Ctrl+Alt+V").is_ok());
        assert!(parse_shortcut("F9").is_ok());
        assert!(parse_shortcut("Ctrl+").is_err());
    }
}
