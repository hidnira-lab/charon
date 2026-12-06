//! R7 (Windows): tray icon with the board's menu, close to tray, and a toast
//! with action buttons that calls back into Rust.
//!
//! Tray and menu events arrive on the main thread inside the window's message
//! pump, even while the window is hidden and egui runs no frames. So showing
//! the window, and quitting, are done there with Win32 calls, not with egui
//! viewport commands (those only apply during a frame).

use eframe::egui;
use std::cell::RefCell;
use std::sync::mpsc::{Receiver, Sender, channel};
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::System::Threading::GetCurrentProcess;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    SW_HIDE, SW_SHOW, SetForegroundWindow, ShowWindow,
};

/// The probe's own AUMID (registered per user by `register_aumid`), so v2's
/// `Charon.Desktop` is never touched. The installer owns this in the real app.
pub const AUMID: &str = "Charon.V3Probe";

/// What the tray asks the UI to do on its next frame.
#[derive(Debug)]
#[allow(dead_code)] // the probe only prints them
pub enum Ask {
    Disconnect,
    KillSwitch(bool),
    Toast(String),
}

thread_local! {
    // Main thread only: dropping it removes the icon before the process exits.
    static TRAY: RefCell<Option<TrayIcon>> = const { RefCell::new(None) };
}

pub struct Tray {
    hwnd: HWND,
    pub asks: Receiver<Ask>,
    pub log: Vec<String>,
}

/// A 32x32 dot in the state colour; the real icons come from the board in F3.
fn icon(rgb: [u8; 3]) -> Icon {
    let mut px = Vec::with_capacity(32 * 32 * 4);
    for y in 0..32 {
        for x in 0..32 {
            let d = ((x as f32 - 15.5).powi(2) + (y as f32 - 15.5).powi(2)).sqrt();
            let a = ((14.0 - d).clamp(0.0, 1.0) * 255.0) as u8;
            px.extend([rgb[0], rgb[1], rgb[2], a]);
        }
    }
    Icon::from_rgba(px, 32, 32).unwrap()
}

pub fn show_window(hwnd: HWND) {
    unsafe {
        ShowWindow(hwnd, SW_SHOW);
        SetForegroundWindow(hwnd);
    }
}

pub fn hide_window(hwnd: HWND) {
    unsafe { ShowWindow(hwnd, SW_HIDE) };
}

/// Gives the pages of a hidden window back to Windows (they fault back in on show).
pub fn trim_memory() {
    unsafe {
        windows_sys::Win32::System::Threading::SetProcessWorkingSetSize(
            GetCurrentProcess(),
            usize::MAX,
            usize::MAX,
        )
    };
}

/// HKCU only: a display name for the AUMID, enough for unpackaged toasts.
pub fn register_aumid() {
    let key = format!(r"HKCU\Software\Classes\AppUserModelId\{AUMID}");
    let _ = std::process::Command::new("reg")
        .args([
            "add",
            &key,
            "/v",
            "DisplayName",
            "/d",
            "Charon v3 probe",
            "/f",
        ])
        .output();
}

impl Tray {
    pub fn new(ctx: &egui::Context, hwnd: HWND) -> Self {
        let open = MenuItem::with_id("open", "Open Charon", true, None);
        let status = MenuItem::with_id("status", "Connected · SRV-01", false, None);
        let disconnect = MenuItem::with_id("disconnect", "Disconnect", true, None);
        let kill = CheckMenuItem::with_id("kill", "Kill switch", true, true, None);
        let test_toast = MenuItem::with_id("toast", "Show a test toast", true, None);
        let quit = MenuItem::with_id("quit", "Quit Charon", true, None);
        let menu = Menu::new();
        menu.append_items(&[
            &status,
            &PredefinedMenuItem::separator(),
            &disconnect,
            &kill,
            &test_toast,
            &PredefinedMenuItem::separator(),
            &open,
            &quit,
        ])
        .unwrap();
        let tray = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(false)
            .with_tooltip("Charon · Connected · SRV-01")
            .with_icon(icon([0x4C, 0xC3, 0x8A]))
            .build()
            .unwrap();
        TRAY.with(|t| *t.borrow_mut() = Some(tray));

        let (tx, asks) = channel();
        let hw = hwnd as usize;
        TrayIconEvent::set_event_handler(Some(move |e: TrayIconEvent| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = e
            {
                show_window(hw as HWND);
            }
        }));
        let (c, tx2): (egui::Context, Sender<Ask>) = (ctx.clone(), tx);
        MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |e: MenuEvent| {
            let send = |a| {
                let _ = tx2.send(a);
                c.request_repaint();
            };
            match e.id.as_ref() {
                "open" => show_window(hw as HWND),
                "quit" => {
                    TRAY.with(|t| t.borrow_mut().take());
                    std::process::exit(0);
                }
                "disconnect" => {
                    // Straight away, without a frame: the window may be hidden.
                    set_state(false);
                    send(Ask::Disconnect)
                }
                "kill" => {
                    // Windows flips the check mark itself; the item is not Send, so mirror it.
                    let on = !KILL.fetch_xor(true, std::sync::atomic::Ordering::Relaxed);
                    send(Ask::KillSwitch(on))
                }
                "toast" => {
                    let r = toast(c.clone(), hw);
                    send(Ask::Toast(format!("toast shown: {r:?}")));
                }
                _ => {}
            }
        })));
        // CHARON_TOAST=1: show the test toast at start (the click still needs a person).
        if std::env::var("CHARON_TOAST").is_ok() {
            eprintln!("[toast] shown: {:?}", toast(ctx.clone(), hw));
        }
        Self {
            hwnd,
            asks,
            log: vec![],
        }
    }

    pub fn hwnd(&self) -> HWND {
        self.hwnd
    }
}

/// Swaps the icon and tooltip, as the state machine will on every change (main thread).
pub fn set_state(connected: bool) {
    {
        TRAY.with(|t| {
            if let Some(t) = t.borrow().as_ref() {
                let (rgb, tip) = if connected {
                    ([0x4C, 0xC3, 0x8A], "Charon · Connected · SRV-01")
                } else {
                    ([0x8A, 0x8A, 0x8A], "Charon · Not connected")
                };
                let _ = t.set_icon(Some(icon(rgb)));
                let _ = t.set_tooltip(Some(tip));
            }
        });
    }
}

/// The board's "SRV-01 stopped answering" toast with two buttons; the click comes back here.
fn toast(ctx: egui::Context, hw: usize) -> Result<(), String> {
    use tauri_winrt_notification::Toast;
    Toast::new(AUMID)
        .title("Reconnecting to SRV-01")
        .text1("SRV-01 stopped answering. Traffic goes direct while Charon retries.")
        .add_button("Stop", "stop")
        .add_button("Open Charon", "open")
        .on_activated(move |action| {
            // Runs on a WinRT thread pool thread.
            if action.as_deref() == Some("open") {
                show_window(hw as HWND);
            }
            *LAST_ACTION.lock().unwrap() = Some(action.unwrap_or_else(|| "body".into()));
            ctx.request_repaint();
            Ok(())
        })
        .show()
        .map_err(|e| e.to_string())
}

static KILL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// The last toast button pressed, for the UI to show.
pub static LAST_ACTION: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
