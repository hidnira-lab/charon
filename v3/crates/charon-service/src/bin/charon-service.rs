//! `charon-service`: the LocalSystem Windows service that owns the Xray tunnel,
//! the persistent WFP kill switch filters, the DPAPI configuration store and the
//! `\\.\pipe\charon` IPC server.
//!
//! The service control manager starts it with no arguments. The options below are
//! for a run from a console (tests, development): `--console` skips the manager.
//!
//!   charon-service [--console] [--data-dir DIR] [--program-dir DIR] [--pipe NAME]

#[cfg(not(windows))]
fn main() {
    eprintln!("charon-service runs on Windows only");
    std::process::exit(1);
}

#[cfg(windows)]
fn main() {
    app::main();
}

#[cfg(windows)]
mod app {
    use charon_service::runtime::{self, Options};
    use charon_service::scm;
    use charon_service::wfp::RealEngine;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;
    use windows_sys::Win32::System::Console::SetConsoleCtrlHandler;

    static INTERRUPTED: AtomicBool = AtomicBool::new(false);

    unsafe extern "system" fn on_ctrl(_: u32) -> i32 {
        INTERRUPTED.store(true, Ordering::SeqCst);
        1 // handled: the run ends by itself and stops the service properly
    }

    /// Accepts `-name`, `--name`, `--name value` and `--name=value`, as the Go
    /// flag package did.
    fn parse(args: impl Iterator<Item = String>) -> Result<(Options, bool), String> {
        let mut opts = Options::default();
        let mut console = false;
        let mut args = args.peekable();
        while let Some(arg) = args.next() {
            let flag = arg.trim_start_matches('-');
            if flag.len() == arg.len() {
                return Err(format!("unexpected argument {arg:?}"));
            }
            let (name, inline) = match flag.split_once('=') {
                Some((n, v)) => (n, Some(v.to_owned())),
                None => (flag, None),
            };
            if name == "console" {
                console = true;
                continue;
            }
            let value = inline
                .or_else(|| args.next())
                .ok_or_else(|| format!("{arg} needs a value"))?;
            match name {
                "data-dir" => opts.data_dir = Some(value.into()),
                "program-dir" => opts.program_dir = Some(value.into()),
                "pipe" => opts.pipe_name = Some(value),
                _ => return Err(format!("unknown option {arg:?}")),
            }
        }
        Ok((opts, console))
    }

    pub fn main() {
        let (opts, console) = parse(std::env::args().skip(1)).unwrap_or_else(|e| {
            eprintln!("charon-service: {e}");
            std::process::exit(2);
        });
        if !console {
            match scm::run(opts.clone()) {
                Ok(()) => return,
                // Started by hand: run in the console instead.
                Err(windows_service::Error::Winapi(e))
                    if e.raw_os_error() == Some(scm::NOT_A_SERVICE) => {}
                Err(e) => {
                    eprintln!("charon-service: the service control manager failed: {e}");
                    std::process::exit(1);
                }
            }
        }
        run_in_console(opts);
    }

    fn run_in_console(opts: Options) {
        // SAFETY: registers a handler that only sets a flag.
        unsafe { SetConsoleCtrlHandler(Some(on_ctrl), 1) };
        let running = runtime::start(opts, RealEngine).unwrap_or_else(|e| {
            eprintln!("charon-service: init failed: {e}");
            std::process::exit(1);
        });
        eprintln!("charon-service: running in the console, Ctrl+C stops it");
        while !INTERRUPTED.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(100));
        }
        running.stop();
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn parsed(a: &[&str]) -> Result<(Options, bool), String> {
            parse(a.iter().map(|s| s.to_string()))
        }

        #[test]
        fn no_arguments_is_what_the_service_manager_passes() {
            let (o, console) = parsed(&[]).unwrap();
            assert!(!console && o.data_dir.is_none() && o.pipe_name.is_none());
        }

        #[test]
        fn the_go_spellings_still_work() {
            let (o, console) = parsed(&[
                "-console",
                "-data-dir",
                r"C:\d",
                "--program-dir=C:\\p",
                "--pipe",
                r"\\.\pipe\x",
            ])
            .unwrap();
            assert!(console);
            assert_eq!(o.data_dir.unwrap().to_str(), Some(r"C:\d"));
            assert_eq!(o.program_dir.unwrap().to_str(), Some(r"C:\p"));
            assert_eq!(o.pipe_name.as_deref(), Some(r"\\.\pipe\x"));
        }

        #[test]
        fn a_mistake_is_an_error_not_a_silent_default() {
            assert!(parsed(&["--nope", "x"]).is_err());
            assert!(parsed(&["--pipe"]).is_err());
            assert!(parsed(&["stray"]).is_err());
        }
    }
}
