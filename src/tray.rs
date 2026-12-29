use crate::config::LanguageMode;
use tray_icon::menu::{CheckMenuItem, Menu, MenuId, MenuItem, PredefinedMenuItem, Submenu};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};

pub struct TrayHandle {
    _tray: Option<TrayIcon>,
    pub id_toggle: MenuId,
    pub id_show: MenuId,
    pub id_lang_auto: MenuId,
    pub id_lang_en: MenuId,
    pub id_lang_mr: MenuId,
    pub id_lang_hi: MenuId,
    pub id_quit: MenuId,
    item_toggle: MenuItem,
    item_auto: CheckMenuItem,
    item_en: CheckMenuItem,
    item_mr: CheckMenuItem,
    item_hi: CheckMenuItem,
}

impl TrayHandle {
    pub fn new(initial_lang: LanguageMode) -> Self {
        let menu = Menu::new();
        let item_toggle = MenuItem::new("Start Listening", true, None);
        let item_show = MenuItem::new("Open TinyASR Voice", true, None);

        let item_auto = CheckMenuItem::new(
            "Auto (EN / मराठी / हिंदी)",
            true,
            initial_lang == LanguageMode::Auto,
            None,
        );
        let item_en = CheckMenuItem::new("English", true, initial_lang == LanguageMode::En, None);
        let item_mr = CheckMenuItem::new("मराठी (Marathi)", true, initial_lang == LanguageMode::Mr, None);
        let item_hi = CheckMenuItem::new("हिंदी (Hindi)", true, initial_lang == LanguageMode::Hi, None);

        let lang_sub = Submenu::new("Language", true);
        let _ = lang_sub.append(&item_auto);
        let _ = lang_sub.append(&item_en);
        let _ = lang_sub.append(&item_mr);
        let _ = lang_sub.append(&item_hi);

        let item_quit = MenuItem::new("Quit", true, None);

        let _ = menu.append(&item_toggle);
        let _ = menu.append(&lang_sub);
        let _ = menu.append(&PredefinedMenuItem::separator());
        let _ = menu.append(&item_show);
        let _ = menu.append(&item_quit);

        let id_toggle = item_toggle.id().clone();
        let id_show = item_show.id().clone();
        let id_lang_auto = item_auto.id().clone();
        let id_lang_en = item_en.id().clone();
        let id_lang_mr = item_mr.id().clone();
        let id_lang_hi = item_hi.id().clone();
        let id_quit = item_quit.id().clone();

        let icon = build_icon(false);
        let tray = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_tooltip("TinyASR Voice — English · मराठी · हिंदी")
            .with_icon(icon)
            .build()
            .map_err(|e| eprintln!("Tray icon unavailable: {e}"))
            .ok();

        Self {
            _tray: tray,
            id_toggle,
            id_show,
            id_lang_auto,
            id_lang_en,
            id_lang_mr,
            id_lang_hi,
            id_quit,
            item_toggle,
            item_auto,
            item_en,
            item_mr,
            item_hi,
        }
    }

    pub fn set_language(&self, mode: LanguageMode) {
        self.item_auto.set_checked(mode == LanguageMode::Auto);
        self.item_en.set_checked(mode == LanguageMode::En);
        self.item_mr.set_checked(mode == LanguageMode::Mr);
        self.item_hi.set_checked(mode == LanguageMode::Hi);
    }

    pub fn set_listening(&self, listening: bool) {
        if listening {
            self.item_toggle.set_text("Stop & Paste");
        } else {
            self.item_toggle.set_text("Start Listening");
        }
        if let Some(ref tray) = self._tray {
            let _ = tray.set_icon(Some(build_icon(listening)));
        }
    }
}

/// Generates a crisp 24x24 RGBA microphone dot icon.
fn build_icon(active: bool) -> Icon {
    let size = 24u32;
    let mut rgba = vec![0u8; (size * size * 4) as usize];
    let (bg_r, bg_g, bg_b) = if active {
        (225u8, 57u8, 70u8) // recording crimson
    } else {
        (17u8, 122u8, 117u8) // calm teal
    };
    let cx = 11.5f32;
    let cy = 11.5f32;
    for y in 0..size {
        for x in 0..size {
            let dx = x as f32 - cx;
            let dy = y as f32 - cy;
            let dist = (dx * dx + dy * dy).sqrt();
            let idx = ((y * size + x) * 4) as usize;
            if dist <= 10.5 {
                let alpha = if dist > 9.5 {
                    ((10.5 - dist).clamp(0.0, 1.0) * 255.0) as u8
                } else {
                    255
                };
                // Draw simple white microphone glyph in the center
                let in_capsule = dx.abs() <= 2.3 && dy >= -5.2 && dy <= 0.8
                    || (dx * dx + (dy + 5.2).powi(2)) <= 2.3f32.powi(2)
                    || (dx * dx + (dy - 0.8).powi(2)) <= 2.3f32.powi(2);
                let arc_r = (dx * dx + (dy - 0.6).powi(2)).sqrt();
                let in_arc = dy >= -0.2 && arc_r >= 3.4 && arc_r <= 4.7;
                let in_stem = dx.abs() <= 0.8 && dy >= 4.4 && dy <= 7.0;
                let in_base = dx.abs() <= 3.0 && (dy - 7.0).abs() <= 0.7;

                if in_capsule || in_arc || in_stem || in_base {
                    rgba[idx] = 255;
                    rgba[idx + 1] = 255;
                    rgba[idx + 2] = 255;
                    rgba[idx + 3] = alpha;
                } else {
                    rgba[idx] = bg_r;
                    rgba[idx + 1] = bg_g;
                    rgba[idx + 2] = bg_b;
                    rgba[idx + 3] = alpha;
                }
            }
        }
    }
    Icon::from_rgba(rgba, size, size).expect("valid icon RGBA")
}
