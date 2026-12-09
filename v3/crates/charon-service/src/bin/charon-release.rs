//! `charon-release`: the emergency tool. When the Charon service cannot start
//! while the persistent kill switch filters hold traffic, running this as an
//! administrator removes every Charon filter, sublayer and provider from the
//! Windows Filtering Platform and brings direct traffic back. The uninstaller runs
//! it too. It needs nothing else of Charon: not the service, not the config.

#[cfg(not(windows))]
fn main() {
    eprintln!("charon-release runs on Windows only");
    std::process::exit(1);
}

#[cfg(windows)]
fn main() {
    use charon_core::driver::Gate;
    use charon_service::wfp::{RealEngine, WfpGate};

    let mut gate = WfpGate::new(RealEngine, None);
    match gate.disarm() {
        Ok(()) => println!("charon-release: all Charon WFP protection filters have been removed."),
        Err(e) => {
            eprintln!("charon-release: failed to remove WFP filters (run as Administrator): {e}");
            std::process::exit(1);
        }
    }
}
