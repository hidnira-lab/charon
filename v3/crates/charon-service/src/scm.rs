//! The Windows service control manager side: report the state, take Stop,
//! Shutdown and power events. Ported from `Handler.Execute` in
//! `v2/platform/windows/service/service_windows.go`.

use crate::hub::Control;
use crate::runtime::{self, Options, SERVICE_NAME};
use crate::wfp::RealEngine;
use charon_core::machine::{Event, Kind};
use std::ffi::OsString;
use std::sync::mpsc;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use windows_service::service::{
    PowerEventParam, ServiceControl, ServiceControlAccept, ServiceExitCode, ServiceState,
    ServiceStatus, ServiceType,
};
use windows_service::service_control_handler::{self, ServiceControlHandlerResult};
use windows_service::{define_windows_service, service_dispatcher};

/// `StartServiceCtrlDispatcher` fails with this when the process was not started
/// by the service control manager (a console run).
pub const NOT_A_SERVICE: i32 = 1063;

/// The command line options, for `service_main`: the manager passes only its own
/// arguments.
static OPTIONS: OnceLock<Options> = OnceLock::new();

define_windows_service!(ffi_service_main, service_main);

/// Hands the process to the service control manager. Returns when the service
/// has stopped. Fails with [`NOT_A_SERVICE`] when run from a console.
pub fn run(opts: Options) -> Result<(), windows_service::Error> {
    let _ = OPTIONS.set(opts);
    service_dispatcher::start(SERVICE_NAME, ffi_service_main)
}

fn service_main(_args: Vec<OsString>) {
    if let Err(e) = run_service() {
        // Nobody reads stderr of a service, but a console run of a broken build does.
        eprintln!("charon-service: {e}");
    }
}

fn status(state: ServiceState, accept: ServiceControlAccept, exit: u32) -> ServiceStatus {
    ServiceStatus {
        service_type: ServiceType::OWN_PROCESS,
        current_state: state,
        controls_accepted: accept,
        exit_code: ServiceExitCode::Win32(exit),
        checkpoint: 0,
        wait_hint: Duration::default(),
        process_id: None,
    }
}

fn run_service() -> windows_service::Result<()> {
    let (stop_tx, stop_rx) = mpsc::channel::<()>();
    // The handler is registered before the service exists, and a wake from sleep
    // may only be passed on once it does.
    let control: Arc<Mutex<Option<Control>>> = Arc::default();
    let for_handler = control.clone();
    let handle = service_control_handler::register(SERVICE_NAME, move |ctl| match ctl {
        ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,
        ServiceControl::Stop | ServiceControl::Shutdown => {
            let _ = stop_tx.send(());
            ServiceControlHandlerResult::NoError
        }
        ServiceControl::PowerEvent(
            PowerEventParam::ResumeAutomatic | PowerEventParam::ResumeSuspend,
        ) => {
            if let Some(c) = for_handler
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .as_ref()
            {
                c.event(Event::new(Kind::SystemResumed));
            }
            ServiceControlHandlerResult::NoError
        }
        _ => ServiceControlHandlerResult::NotImplemented,
    })?;

    handle.set_service_status(status(
        ServiceState::StartPending,
        ServiceControlAccept::empty(),
        0,
    ))?;
    let opts = OPTIONS.get().cloned().unwrap_or_default();
    let running = match runtime::start(opts, RealEngine) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("charon-service: start failed: {e}");
            // Win32 exit code 1, as the Go service returned.
            handle.set_service_status(status(
                ServiceState::Stopped,
                ServiceControlAccept::empty(),
                1,
            ))?;
            return Ok(());
        }
    };
    *control.lock().unwrap_or_else(|e| e.into_inner()) = Some(running.control().clone());
    handle.set_service_status(status(
        ServiceState::Running,
        ServiceControlAccept::STOP
            | ServiceControlAccept::SHUTDOWN
            | ServiceControlAccept::POWER_EVENT,
        0,
    ))?;

    let _ = stop_rx.recv();

    handle.set_service_status(status(
        ServiceState::StopPending,
        ServiceControlAccept::empty(),
        0,
    ))?;
    running.stop();
    handle.set_service_status(status(
        ServiceState::Stopped,
        ServiceControlAccept::empty(),
        0,
    ))?;
    Ok(())
}
