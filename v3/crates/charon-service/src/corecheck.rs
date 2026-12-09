//! Tries an Xray binary before it replaces the one that runs: does it take every
//! saved config, and does it pass the four checks of a connect. Ported from
//! `TestSavedConfigs` and `ProbeHandshake` in `v2/platform/windows/supervisor`.

use crate::supervisor::{CREATE_NO_WINDOW, tie_to_service};
use charon_core::proto::{Config, Server};
use charon_core::{verify, xrayconfig};
use std::io::Write;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, TcpListener};
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

fn command(xray: &Path, args: &[&str]) -> Command {
    let mut cmd = Command::new(xray);
    cmd.args(args).creation_flags(CREATE_NO_WINDOW);
    if let Some(dir) = xray.parent().filter(|d| !d.as_os_str().is_empty()) {
        cmd.current_dir(dir);
    }
    cmd
}

/// `xray run -test` on the config of every saved server. It only reads the
/// config, nothing binds or changes.
pub fn test_saved_configs(
    xray: &Path,
    cfg: &Config,
    opts: &xrayconfig::Options,
) -> Result<(), String> {
    for server in &cfg.servers {
        let raw = xrayconfig::build(server, cfg, opts)
            .map_err(|e| format!("server {}: {e}", server.id))?;
        let mut child = command(xray, &["run", "-test", "-c", "stdin:"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("cannot start xray: {e}"))?;
        if let Some(mut stdin) = child.stdin.take() {
            std::thread::spawn(move || {
                let _ = stdin.write_all(raw.as_bytes());
            });
        }
        let out = child.wait_with_output().map_err(|e| e.to_string())?;
        if !out.status.success() {
            // The message names the server by its id, never by address or key.
            return Err(format!(
                "server {} rejected by xray -test ({})",
                server.id, out.status
            ));
        }
    }
    Ok(())
}

/// Runs the core the way a connect would, without the TUN: Xray with only a SOCKS
/// inbound on a free local port, and the four checks of the verifier through it
/// against `server`. The adapter, the routes and the WFP filters are not touched,
/// so it can run while the tunnel is idle.
pub fn probe_handshake(
    xray: &Path,
    server: &Server,
    cfg: &Config,
    egress_url: &str,
    timeout: Duration,
    log: verify::Log,
) -> Result<(), String> {
    let port = TcpListener::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0))
        .and_then(|l| l.local_addr())
        .map_err(|e| e.to_string())?
        .port();

    // "Only listed" would send the checks around the proxy, which says nothing
    // about the core.
    let mut trial = cfg.clone();
    trial.split = None;
    let opts = xrayconfig::Options {
        no_tun: true,
        socks_port: port,
        ..Default::default()
    };
    let raw = xrayconfig::build(server, &trial, &opts).map_err(|e| e.to_string())?;

    let mut child = command(xray, &["run", "-c", "stdin:"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("cannot start xray: {e}"))?;
    // Ended on every way out of here.
    struct Kill(std::process::Child);
    impl Drop for Kill {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    if let Some(mut stdin) = child.stdin.take() {
        std::thread::spawn(move || {
            let _ = stdin.write_all(raw.as_bytes());
        });
    }
    let handle = child.as_raw_handle();
    let _guard = Kill(child);
    let _ = tie_to_service(handle as _);

    let mut v = verify::Verifier::new(SocketAddr::from((Ipv4Addr::LOCALHOST, port)));
    v.egress_url = egress_url.to_owned();
    v.log = Some(log);
    v.verify(server, &trial, Instant::now() + timeout)
        .map(drop)
        .map_err(|reason| format!("handshake check failed: {reason:?}"))
}

#[cfg(test)]
mod tests;
