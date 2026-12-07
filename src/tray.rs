//! The menu-bar (macOS) / system-tray (Windows) icon.

use eframe::egui;
use tray_icon::menu::{Menu, MenuEvent, MenuItem};
use tray_icon::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

use crate::i18n::Lang;
use crate::platform::{self, Anchor};

pub struct Tray {
    icon: TrayIcon,
    quit: MenuItem,
}

impl Tray {
    /// Must be called on the main thread once the event loop runs (on macOS the
    /// status item cannot be created earlier).
    pub fn create(ctx: &egui::Context, lang: Lang) -> Option<Tray> {
        let mac = cfg!(target_os = "macos");
        // macOS: a black template image that the system recolours for light and dark
        // menu bars. Windows: the colour icon.
        let png: &[u8] = if mac {
            include_bytes!("../assets/tray.png")
        } else {
            include_bytes!("../assets/32x32.png")
        };
        let img = image::load_from_memory(png).ok()?.into_rgba8();
        let (width, height) = img.dimensions();
        let image = tray_icon::Icon::from_rgba(img.into_raw(), width, height).ok()?;

        let quit = MenuItem::new(lang.t("tray_quit"), true, None);
        let menu = Menu::new();
        menu.append(&quit).ok()?;

        let icon = TrayIconBuilder::new()
            .with_icon(image)
            .with_icon_as_template(mac)
            .with_tooltip(lang.t("app_name"))
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(false) // left click toggles the panel, right click opens the menu
            .build()
            .ok()?;

        let quit_id = quit.id().clone();
        MenuEvent::set_event_handler(Some(move |event: MenuEvent| {
            if event.id == quit_id {
                std::process::exit(0); // settings are saved on every change
            }
        }));

        let ctx = ctx.clone();
        TrayIconEvent::set_event_handler(Some(move |event: TrayIconEvent| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, rect, .. } =
                event
            {
                platform::toggle(Anchor {
                    x: rect.position.x,
                    y: rect.position.y,
                    w: rect.size.width as f64,
                    h: rect.size.height as f64,
                });
                ctx.request_repaint();
            }
        }));

        Some(Tray { icon, quit })
    }

    pub fn set_language(&self, lang: Lang) {
        self.quit.set_text(lang.t("tray_quit"));
        let _ = self.icon.set_tooltip(Some(lang.t("app_name")));
    }
}
