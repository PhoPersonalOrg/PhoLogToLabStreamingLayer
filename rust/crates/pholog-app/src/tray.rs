use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Duration;

use eframe::egui;
use tray_icon::menu::{Menu, MenuEvent, MenuId, MenuItem};
use tray_icon::{Icon, MouseButton, TrayIcon, TrayIconBuilder, TrayIconEvent};

pub const LOGGER_WINDOW_TITLE: &str = "LSL Logger with XDF Recording";

static EXIT_REQUESTED: AtomicBool = AtomicBool::new(false);

pub fn take_exit_requested() -> bool {
    EXIT_REQUESTED.swap(false, Ordering::SeqCst)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayAction {
    Show,
    QuickLog,
    Exit,
}

pub struct TrayController {
    tray: Option<TrayIcon>,
    rx: Receiver<TrayAction>,
    show_id: MenuId,
    quick_id: MenuId,
    exit_id: MenuId,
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

        // tray-icon/muda store handlers in a OnceCell. Register them before the
        // tray exists so an early mouse-move cannot lock the handler as None.
        let ctx_menu = ctx.clone();
        let tx_menu = tx.clone();
        let show_id_menu = show_id.clone();
        let quick_id_menu = quick_id.clone();
        let exit_id_menu = exit_id.clone();
        MenuEvent::set_event_handler(Some(move |event: MenuEvent| {
            if let Some(act) = menu_action(&event.id, &show_id_menu, &quick_id_menu, &exit_id_menu)
            {
                dispatch_tray_action(&tx_menu, &ctx_menu, act);
            }
        }));

        let ctx_click = ctx.clone();
        let tx_click = tx.clone();
        TrayIconEvent::set_event_handler(Some(move |event: TrayIconEvent| {
            if let TrayIconEvent::DoubleClick {
                button: MouseButton::Left,
                ..
            } = event
            {
                dispatch_tray_action(&tx_click, &ctx_click, TrayAction::Show);
            }
        }));

        let tray = circle_icon(false).and_then(|icon| {
            TrayIconBuilder::new()
                .with_tooltip("PhoLog (idle)")
                .with_menu(Box::new(menu))
                .with_menu_on_left_click(false)
                .with_icon(icon)
                .build()
                .ok()
        });

        #[cfg(windows)]
        windows_tray::install_double_click_hook(tx, ctx.clone());

        // Hidden eframe windows often stop receiving redraws, so tray actions would
        // otherwise sit in the channel until the next visible frame.
        let ctx_tick = ctx.clone();
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_millis(100));
            ctx_tick.request_repaint();
        });

        Self {
            tray,
            rx,
            show_id,
            quick_id,
            exit_id,
        }
    }

    pub fn drain(&self) -> Vec<TrayAction> {
        let mut actions: Vec<TrayAction> = self.rx.try_iter().collect();
        while let Ok(event) = MenuEvent::receiver().try_recv() {
            if let Some(act) = menu_action(&event.id, &self.show_id, &self.quick_id, &self.exit_id)
            {
                actions.push(act);
            }
        }
        while let Ok(event) = TrayIconEvent::receiver().try_recv() {
            if let TrayIconEvent::DoubleClick {
                button: MouseButton::Left,
                ..
            } = event
            {
                actions.push(TrayAction::Show);
            }
        }
        actions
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

fn menu_action(
    id: &MenuId,
    show_id: &MenuId,
    quick_id: &MenuId,
    exit_id: &MenuId,
) -> Option<TrayAction> {
    if id == show_id {
        Some(TrayAction::Show)
    } else if id == quick_id {
        Some(TrayAction::QuickLog)
    } else if id == exit_id {
        Some(TrayAction::Exit)
    } else {
        None
    }
}

fn dispatch_tray_action(tx: &Sender<TrayAction>, ctx: &egui::Context, action: TrayAction) {
    if matches!(action, TrayAction::Show | TrayAction::QuickLog) {
        restore_logger_window();
    }
    if action == TrayAction::Exit {
        EXIT_REQUESTED.store(true, Ordering::SeqCst);
    }
    let _ = tx.send(action);
    ctx.request_repaint();
}

pub fn restore_logger_window() {
    #[cfg(windows)]
    windows_restore::restore_window_by_title(LOGGER_WINDOW_TITLE);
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

#[cfg(windows)]
mod windows_restore {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;

    pub type Hwnd = *mut core::ffi::c_void;
    type Bool = i32;
    type Lparam = isize;

    const SW_SHOW: i32 = 5;
    const SW_RESTORE: i32 = 9;

    #[link(name = "user32")]
    extern "system" {
        fn EnumWindows(cb: unsafe extern "system" fn(Hwnd, Lparam) -> Bool, lparam: Lparam) -> Bool;
        fn GetWindowThreadProcessId(hwnd: Hwnd, pid: *mut u32) -> u32;
        fn GetWindowTextW(hwnd: Hwnd, buf: *mut u16, max: i32) -> i32;
        fn GetClassNameW(hwnd: Hwnd, buf: *mut u16, max: i32) -> i32;
        fn ShowWindow(hwnd: Hwnd, cmd: i32) -> Bool;
        fn SetForegroundWindow(hwnd: Hwnd) -> Bool;
        fn IsIconic(hwnd: Hwnd) -> Bool;
    }

    struct Search {
        pid: u32,
        title: Option<String>,
        class_name: Option<String>,
        found: Hwnd,
    }

    pub fn restore_window_by_title(title: &str) {
        if let Some(hwnd) = find_process_window(Some(title), None) {
            unsafe {
                if IsIconic(hwnd) != 0 {
                    ShowWindow(hwnd, SW_RESTORE);
                }
                ShowWindow(hwnd, SW_SHOW);
                SetForegroundWindow(hwnd);
            }
        }
    }

    pub fn find_tray_hwnd() -> Option<Hwnd> {
        find_process_window(None, Some("tray_icon_app"))
    }

    fn find_process_window(title: Option<&str>, class_name: Option<&str>) -> Option<Hwnd> {
        let mut search = Search {
            pid: std::process::id(),
            title: title.map(str::to_string),
            class_name: class_name.map(str::to_string),
            found: std::ptr::null_mut(),
        };
        unsafe {
            EnumWindows(enum_proc, &mut search as *mut Search as Lparam);
        }
        if search.found.is_null() {
            None
        } else {
            Some(search.found)
        }
    }

    unsafe extern "system" fn enum_proc(hwnd: Hwnd, lparam: Lparam) -> Bool {
        let search = &mut *(lparam as *mut Search);
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid != search.pid {
            return 1;
        }
        if let Some(class_name) = &search.class_name {
            let mut buf = [0u16; 256];
            let len = GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
            if len <= 0 {
                return 1;
            }
            let text = OsString::from_wide(&buf[..len as usize])
                .to_string_lossy()
                .into_owned();
            if text == *class_name {
                search.found = hwnd;
                return 0;
            }
            return 1;
        }
        if let Some(title) = &search.title {
            let mut buf = [0u16; 512];
            let len = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
            if len <= 0 {
                return 1;
            }
            let text = OsString::from_wide(&buf[..len as usize])
                .to_string_lossy()
                .into_owned();
            if text == *title {
                search.found = hwnd;
                return 0;
            }
        }
        1
    }
}

#[cfg(windows)]
mod windows_tray {
    use std::sync::mpsc::Sender;
    use std::sync::{Mutex, OnceLock};

    use eframe::egui;

    use super::{windows_restore, TrayAction};

    const WM_USER_TRAYICON: u32 = 6002;
    const WM_LBUTTONDBLCLK: u32 = 0x0203;
    const GWLP_WNDPROC: i32 = -4;

    struct TrayHook {
        tx: Mutex<Sender<TrayAction>>,
        ctx: egui::Context,
        orig: isize,
    }

    static TRAY_HOOK: OnceLock<TrayHook> = OnceLock::new();

    type Hwnd = windows_restore::Hwnd;
    type Wparam = usize;
    type Lparam = isize;
    type Lresult = isize;

    #[link(name = "user32")]
    extern "system" {
        fn SetWindowLongPtrW(hwnd: Hwnd, index: i32, new: isize) -> isize;
        fn CallWindowProcW(
            prev: isize,
            hwnd: Hwnd,
            msg: u32,
            wparam: Wparam,
            lparam: Lparam,
        ) -> Lresult;
    }

    pub fn install_double_click_hook(tx: Sender<TrayAction>, ctx: egui::Context) {
        let Some(hwnd) = windows_restore::find_tray_hwnd() else {
            return;
        };
        unsafe {
            let orig = SetWindowLongPtrW(hwnd, GWLP_WNDPROC, tray_subclass as *const () as isize);
            let _ = TRAY_HOOK.set(TrayHook {
                tx: Mutex::new(tx),
                ctx,
                orig,
            });
        }
    }

    unsafe extern "system" fn tray_subclass(
        hwnd: Hwnd,
        msg: u32,
        wparam: Wparam,
        lparam: Lparam,
    ) -> Lresult {
        if msg == WM_USER_TRAYICON && (lparam as u32) == WM_LBUTTONDBLCLK {
            if let Some(hook) = TRAY_HOOK.get() {
                super::restore_logger_window();
                if let Ok(tx) = hook.tx.lock() {
                    let _ = tx.send(TrayAction::Show);
                }
                hook.ctx.request_repaint();
            }
        }
        let orig = TRAY_HOOK.get().map(|hook| hook.orig).unwrap_or(0);
        if orig == 0 {
            0
        } else {
            CallWindowProcW(orig, hwnd, msg, wparam, lparam)
        }
    }
}
