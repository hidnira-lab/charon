//! What the window asks Windows for itself: links, the start at sign in, a
//! service restart, the system language and the device's position.

use crate::prefs::Language;
use crate::tr::Lang;
use std::os::windows::process::CommandExt;
use std::process::{Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::thread;
use std::time::{Duration, Instant};

/// Keeps console tools from flashing a window.
const NO_WINDOW: u32 = 0x0800_0000;
const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
/// The installer removes this value on uninstall.
const RUN_VALUE: &str = "Charon";

fn quiet(program: &str) -> Command {
    let mut c = Command::new(program);
    c.creation_flags(NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    c
}

/// Opens one of Charon's own https links in the browser.
pub fn open_url(url: &str) {
    if url.starts_with("https://") {
        let _ = quiet("rundll32.exe")
            .args(["url.dll,FileProtocolHandler", url])
            .spawn();
    }
}

pub fn starts_at_sign_in() -> bool {
    quiet("reg.exe")
        .args(["query", RUN_KEY, "/v", RUN_VALUE])
        .status()
        .is_ok_and(|s| s.success())
}

/// True when the registry took the change.
pub fn set_start_at_sign_in(on: bool) -> bool {
    let mut reg = quiet("reg.exe");
    if on {
        let Ok(exe) = std::env::current_exe() else {
            return false;
        };
        let command = format!("\"{}\"", exe.display());
        reg.args(["add", RUN_KEY, "/v", RUN_VALUE, "/d", &command, "/f"]);
    } else {
        reg.args(["delete", RUN_KEY, "/v", RUN_VALUE, "/f"]);
    }
    reg.status().is_ok_and(|s| s.success())
}

/// Stopping the service needs administrator rights (Windows asks), starting it
/// does not. The message arrives when both are done.
pub fn restart_service(wake: impl Fn() + Send + 'static) -> Receiver<()> {
    let (done, rx) = channel();
    thread::spawn(move || {
        let name = charon_service::runtime::SERVICE_NAME;
        let stop = format!(
            "Start-Process sc.exe -ArgumentList 'stop','{name}' -Verb RunAs -Wait \
             -WindowStyle Hidden"
        );
        let stopped = quiet("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-Command", &stop])
            .status()
            .is_ok_and(|s| s.success());
        if stopped {
            // The service needs a moment to reach "stopped".
            for _ in 0..20 {
                thread::sleep(Duration::from_millis(500));
                if quiet("sc.exe")
                    .args(["start", name])
                    .status()
                    .is_ok_and(|s| s.success())
                {
                    break;
                }
            }
        }
        let _ = done.send(());
        wake();
    });
    rx
}

pub fn system_language() -> Lang {
    use windows_sys::Win32::Globalization::GetUserDefaultLocaleName;
    let mut name = [0u16; 85];
    // SAFETY: a buffer of the stated length, which the call fills.
    let n = unsafe { GetUserDefaultLocaleName(name.as_mut_ptr(), name.len() as i32) };
    let name = String::from_utf16_lossy(&name[..usize::try_from(n - 1).unwrap_or(0)]);
    Lang::from_code(name.split('-').next().unwrap_or_default())
}

pub fn language(choice: Language) -> Lang {
    match choice {
        Language::System => system_language(),
        Language::En => Lang::En,
        Language::Id => Lang::Id,
        Language::Zh => Lang::Zh,
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Position {
    At(f64, f64),
    Denied,
    Unavailable,
}

/// Windows location service, read through .NET so no new dependency is needed.
const LOCATE: &str = r"
$ErrorActionPreference = 'Stop'
try {
  Add-Type -AssemblyName System.Device
  $w = New-Object System.Device.Location.GeoCoordinateWatcher([System.Device.Location.GeoPositionAccuracy]::Default)
  [void]$w.TryStart($false, [TimeSpan]::FromSeconds(3))
  $sw = [Diagnostics.Stopwatch]::StartNew()
  while ($sw.Elapsed.TotalSeconds -lt 10 -and $w.Status -ne 'Ready' -and $w.Status -ne 'Disabled') { Start-Sleep -Milliseconds 200 }
  $l = $w.Position.Location
  if ($w.Status -eq 'Ready' -and -not $l.IsUnknown) {
    [string]::Format([cultureinfo]::InvariantCulture, 'found {0} {1}', $l.Latitude, $l.Longitude)
  } elseif ($w.Permission -eq 'Denied' -or $w.Status -eq 'Disabled') {
    'denied'
  } else {
    'unavailable'
  }
} catch {
  'unavailable'
}
";

fn parse_position(out: &str) -> Position {
    for line in out.lines().map(str::trim) {
        if line == "denied" {
            return Position::Denied;
        }
        let mut words = line.strip_prefix("found ").unwrap_or_default().split(' ');
        let mut number = || words.next()?.parse::<f64>().ok();
        if let (Some(lat), Some(lon)) = (number(), number())
            && lat.abs() <= 90.0
            && lon.abs() <= 180.0
        {
            return Position::At(lat, lon);
        }
    }
    Position::Unavailable
}

fn read_position() -> Position {
    let child = quiet("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", LOCATE])
        .stdout(Stdio::piped())
        .spawn();
    let Ok(mut child) = child else {
        return Position::Unavailable;
    };
    let start = Instant::now();
    while matches!(child.try_wait(), Ok(None)) {
        if start.elapsed() > Duration::from_secs(20) {
            let _ = child.kill();
            break;
        }
        thread::sleep(Duration::from_millis(200));
    }
    child.wait_with_output().map_or(Position::Unavailable, |o| {
        parse_position(&String::from_utf8_lossy(&o.stdout))
    })
}

/// What a location try found: the city and its country code.
pub type Located = Result<(String, String), Position>;

/// Asks the device where it is and turns that into a city. The position is
/// dropped at once.
pub fn locate(wake: impl Fn() + Send + 'static) -> Receiver<Located> {
    let (found, rx) = channel();
    thread::spawn(move || {
        let answer = match read_position() {
            Position::At(lat, lon) => crate::city::nearest(lat, lon).ok_or(Position::Unavailable),
            other => Err(other),
        };
        let _ = found.send(answer);
        wake();
    });
    rx
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_the_script_prints() {
        assert_eq!(parse_position("found 1.5 -2\r\n"), Position::At(1.5, -2.0));
        assert_eq!(parse_position("denied"), Position::Denied);
        assert_eq!(parse_position("found 91 0"), Position::Unavailable);
        assert_eq!(parse_position(""), Position::Unavailable);
    }
}
