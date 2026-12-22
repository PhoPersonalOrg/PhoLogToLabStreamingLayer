use std::sync::mpsc::{self, Receiver};

use eframe::egui;
use tray_icon::menu::{Menu, MenuEvent, MenuItem};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayAction {
    Show,
    QuickLog,
    Exit,
}

pub struct TrayController {
    tray: Option<TrayIcon>,
    rx: Receiver<TrayAction>,
}

impl TrayController {
    pub fn init(ctx: &egui::Context) -> Self {
        let (tx, rx) = mpsc::channel();
        let show_item = MenuItem::new("Show App", true, None);
        let quick_item = MenuItem::new("Quick Log", true, None);
        let exit_item = MenuItem::new("Exit", true, None);
        let show_id = show_item.id().clone();
        let quick_id = quick_item.id().clone();
        let exit_id = exit_item.id().clone();
        let menu = Menu::new();
        let _ = menu.append(&show_item);
        let _ = menu.append(&quick_item);
        let _ = menu.append(&exit_item);

        let tray = circle_icon(false).and_then(|icon| {
            TrayIconBuilder::new()
                .with_tooltip("PhoLog (idle)")
                .with_menu(Box::new(menu))
                .with_icon(icon)
                .build()
                .ok()
        });

        let ctx_menu = ctx.clone();
        MenuEvent::set_event_handler(Some(move |event: MenuEvent| {
            let action = if event.id == show_id {
                Some(TrayAction::Show)
            } else if event.id == quick_id {
                Some(TrayAction::QuickLog)
            } else if event.id == exit_id {
                Some(TrayAction::Exit)
            } else {
                None
            };
            if let Some(act) = action {
                let _ = tx.send(act);
                ctx_menu.request_repaint();
            }
        }));

        Self { tray, rx }
    }

    pub fn drain(&self) -> Vec<TrayAction> {
        self.rx.try_iter().collect()
    }

    pub fn set_recording(&self, recording: bool, tooltip: &str) {
        if let Some(tray) = &self.tray {
            if let Some(icon) = circle_icon(recording) {
                let _ = tray.set_icon(Some(icon));
            }
            let _ = tray.set_tooltip(Some(tooltip));
        }
    }
}

fn circle_icon(recording: bool) -> Option<Icon> {
    let size = 32u32;
    let mut rgba = vec![0u8; (size * size * 4) as usize];
    let (r, g, b) = if recording {
        (229u8, 57u8, 53u8)
    } else {
        (41u8, 128u8, 185u8)
    };
    let center = (size as f32 - 1.0) / 2.0;
    let radius_sq = 12.5_f32 * 12.5_f32;
    for y in 0..size {
        for x in 0..size {
            let dx = x as f32 - center;
            let dy = y as f32 - center;
            if dx * dx + dy * dy <= radius_sq {
                let idx = ((y * size + x) * 4) as usize;
                rgba[idx] = r;
                rgba[idx + 1] = g;
                rgba[idx + 2] = b;
                rgba[idx + 3] = 255;
            }
        }
    }
    Icon::from_rgba(rgba, size, size).ok()
}
