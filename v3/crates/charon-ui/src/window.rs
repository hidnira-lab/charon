//! What the window needs from Windows: showing and hiding itself, one Charon
//! window per sign in, and its notifications.

use crate::toast_view::{Act, Kind, Spec};
use eframe::egui;
use std::sync::mpsc::{Receiver, Sender, channel};
use windows::Data::Xml::Dom::XmlDocument;
use windows::Foundation::TypedEventHandler;
use windows::UI::Notifications::{
    ToastActivatedEventArgs, ToastNotification, ToastNotificationManager,
};
use windows::core::{HSTRING, IInspectable, Interface};
use windows_sys::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError, HWND, WAIT_OBJECT_0};
use windows_sys::Win32::System::StationsAndDesktops::{CloseDesktop, OpenInputDesktop};
use windows_sys::Win32::System::Threading::{
    CreateEventW, CreateMutexW, GetCurrentProcess, INFINITE, SetEvent, SetProcessWorkingSetSize,
    WaitForSingleObject,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    ASFW_ANY, AllowSetForegroundWindow, GetForegroundWindow, IsIconic, IsWindowVisible, SW_HIDE,
    SW_RESTORE, SW_SHOW, SetForegroundWindow, ShowWindow,
};

/// The installer's and v2's; the uninstaller removes its registration.
const AUMID: &str = "Charon.Desktop";
const GROUP: &str = "charon";

pub fn show(hwnd: usize) {
    let hwnd = hwnd as HWND;
    // SAFETY: calls on a window handle of this process.
    unsafe {
        let how = if IsIconic(hwnd) != 0 {
            SW_RESTORE
        } else {
            SW_SHOW
        };
        ShowWindow(hwnd, how);
        SetForegroundWindow(hwnd);
    }
}

/// Hides the window and gives its pages back to Windows; they fault back in
/// when it is shown.
pub fn hide(hwnd: usize) {
    // SAFETY: a window handle of this process and the process's own pseudo handle.
    unsafe {
        ShowWindow(hwnd as HWND, SW_HIDE);
        SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
    }
}

pub fn visible(hwnd: usize) -> bool {
    // SAFETY: a read of window state.
    unsafe { IsWindowVisible(hwnd as HWND) != 0 }
}

/// The user is looking at the window.
pub fn in_front(hwnd: usize) -> bool {
    let hwnd = hwnd as HWND;
    // SAFETY: reads of window state.
    unsafe { IsWindowVisible(hwnd) != 0 && IsIconic(hwnd) == 0 && GetForegroundWindow() == hwnd }
}

/// The lock screen, or another desktop the user's windows are not on.
pub fn locked() -> bool {
    const SWITCH_DESKTOP: u32 = 0x0100;
    // SAFETY: the desktop handle is closed right away.
    unsafe {
        let desktop = OpenInputDesktop(0, 0, SWITCH_DESKTOP);
        if desktop.is_null() {
            return true;
        }
        CloseDesktop(desktop);
    }
    false
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

/// The first window of a sign in. A later start asks it to come forward and
/// gets `None`.
pub struct Instance {
    /// Signalled by a later start.
    event: usize,
}

impl Instance {
    pub fn claim(name: &str) -> Option<Self> {
        let mutex = wide(&format!("Local\\{name}.window"));
        let event = wide(&format!("Local\\{name}.show"));
        // SAFETY: nul terminated names; the handles live as long as the process.
        unsafe {
            let held = CreateMutexW(std::ptr::null(), 0, mutex.as_ptr());
            let taken = GetLastError() == ERROR_ALREADY_EXISTS;
            let event = CreateEventW(std::ptr::null(), 0, 0, event.as_ptr());
            if !held.is_null() && taken {
                // This start was asked for by the user, so it may hand the
                // foreground over.
                AllowSetForegroundWindow(ASFW_ANY);
                SetEvent(event);
                return None;
            }
            Some(Self {
                event: event as usize,
            })
        }
    }

    /// Shows the window each time a later start asks.
    pub fn watch(self, hwnd: usize, ctx: egui::Context) {
        std::thread::spawn(move || {
            // SAFETY: an event handle that is never closed.
            while unsafe { WaitForSingleObject(self.event as _, INFINITE) } == WAIT_OBJECT_0 {
                show(hwnd);
                ctx.request_repaint();
            }
        });
    }
}

pub struct Toasts {
    tx: Sender<Act>,
    pressed: Receiver<Act>,
    ctx: egui::Context,
    hwnd: usize,
}

impl Toasts {
    pub fn new(ctx: &egui::Context, hwnd: usize) -> Self {
        let (tx, pressed) = channel();
        register();
        Self {
            tx,
            pressed,
            ctx: ctx.clone(),
            hwnd,
        }
    }

    /// `quiet` replaces the one on screen without popping up again.
    pub fn show(&self, spec: &Spec, quiet: bool) {
        // A notification that cannot be shown is not worth an error screen.
        let _ = self.try_show(spec, quiet);
    }

    fn try_show(&self, spec: &Spec, quiet: bool) -> windows::core::Result<()> {
        let doc = XmlDocument::new()?;
        doc.LoadXml(&HSTRING::from(crate::toast_view::xml(spec, locked())))?;
        let toast = ToastNotification::CreateToastNotification(&doc)?;
        toast.SetTag(&HSTRING::from(spec.kind.tag()))?;
        toast.SetGroup(&HSTRING::from(GROUP))?;
        toast.SetSuppressPopup(quiet)?;
        let (tx, ctx, hwnd) = (self.tx.clone(), self.ctx.clone(), self.hwnd);
        // Runs on a WinRT thread.
        toast.Activated(&TypedEventHandler::<ToastNotification, IInspectable>::new(
            move |_, args| {
                let argument = args
                    .as_ref()
                    .and_then(|a| a.cast::<ToastActivatedEventArgs>().ok())
                    .and_then(|a| a.Arguments().ok())
                    .map(|a| a.to_string());
                if let Some(act) = argument.as_deref().and_then(Act::from_argument) {
                    // The window comes up at once: a hidden one runs no frame
                    // that could do it.
                    if matches!(act, Act::Open | Act::SeeUsage) {
                        show(hwnd);
                    }
                    let _ = tx.send(act);
                    ctx.request_repaint();
                }
                Ok(())
            },
        ))?;
        ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(AUMID))?.Show(&toast)
    }

    pub fn remove(&self, kind: Kind) {
        let _ = ToastNotificationManager::History().and_then(|h| {
            h.RemoveGroupedTagWithId(
                &HSTRING::from(kind.tag()),
                &HSTRING::from(GROUP),
                &HSTRING::from(AUMID),
            )
        });
    }

    /// Their buttons do nothing once the window is gone.
    pub fn clear(&self) {
        let _ =
            ToastNotificationManager::History().and_then(|h| h.ClearWithId(&HSTRING::from(AUMID)));
    }

    pub fn pressed(&self) -> Vec<Act> {
        self.pressed.try_iter().collect()
    }
}

/// Notifications of an unpackaged program need a name under its id.
fn register() {
    let key = format!(r"HKCU\Software\Classes\AppUserModelId\{AUMID}");
    let _ = crate::system::quiet("reg.exe")
        .args(["add", &key, "/v", "DisplayName", "/d", "Charon", "/f"])
        .spawn();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_start_finds_the_first() {
        let name = format!("charon-test-{}", std::process::id());
        let first = Instance::claim(&name);
        assert!(first.is_some());
        assert!(Instance::claim(&name).is_none());
    }
}
