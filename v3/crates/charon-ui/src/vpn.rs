//! R5 probe: Xray (Go, libxray.so) inside this process, fed with the
//! VpnService TUN fd. Kotlin owns the VpnService; Rust owns Xray.

use jni::errors::LogErrorAndDefault;
use jni::objects::{Global, JObject, JString};
use jni::{EnvUnowned, JValue, JavaVM, jni_sig, jni_str};
use std::ffi::{CStr, c_char, c_int};
use std::sync::{Arc, Mutex, OnceLock};

#[link(name = "xray")]
unsafe extern "C" {
    fn CharonXrayStart(
        config: *const c_char,
        len: c_int,
        tun_fd: c_int,
        protect: extern "C" fn(c_int) -> c_int,
    ) -> *mut c_char;
    fn CharonXrayStop() -> *mut c_char;
    fn CharonXrayTraffic(up: *mut i64, down: *mut i64) -> c_int;
    fn CharonFree(p: *mut c_char);
}

static VM: OnceLock<JavaVM> = OnceLock::new();
static SERVICE: Mutex<Option<Arc<Global<JObject<'static>>>>> = Mutex::new(None);
pub static STATUS: Mutex<String> = Mutex::new(String::new());

fn set_status(s: String) {
    log::info!("vpn: {s}");
    *STATUS.lock().unwrap() = s;
}

/// Takes an error string from libxray, or None for success.
fn take(p: *mut c_char) -> Option<String> {
    if p.is_null() {
        return None;
    }
    let s = unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned();
    unsafe { CharonFree(p) };
    Some(s)
}

/// Called by Xray (on Go threads) for every outgoing socket.
extern "C" fn protect(fd: c_int) -> c_int {
    let (Some(vm), Some(svc)) = (VM.get(), SERVICE.lock().unwrap().clone()) else {
        return 0;
    };
    let ok = vm.attach_current_thread(|env| -> jni::errors::Result<bool> {
        env.call_method(
            svc.as_obj(),
            jni_str!("protect"),
            jni_sig!("(I)Z"),
            &[JValue::Int(fd)],
        )?
        .z()
    });
    match ok {
        Ok(true) => 1,
        other => {
            log::warn!("protect({fd}) failed: {other:?}");
            0
        }
    }
}

/// Bytes (up, down) through the proxy outbound, if Xray runs.
pub fn traffic() -> Option<(i64, i64)> {
    let (mut up, mut down) = (0, 0);
    (unsafe { CharonXrayTraffic(&mut up, &mut down) } == 1).then_some((up, down))
}

/// Asks the activity to start or stop the VpnService (`startVpn` / `stopVpn`).
pub fn request(app: &android_activity::AndroidApp, start: bool) {
    let res = if start {
        activity_call(app, jni_str!("startVpn"))
    } else {
        activity_call(app, jni_str!("stopVpn"))
    };
    if let Err(e) = res {
        set_status(format!("request failed: {e}"));
    }
}

/// Calls a `()V` method of `MainActivity`.
pub fn activity_call(
    app: &android_activity::AndroidApp,
    name: &'static jni::strings::JNIStr,
) -> jni::errors::Result<()> {
    let vm = unsafe { JavaVM::from_raw(app.vm_as_ptr().cast()) };
    let activity = app.activity_as_ptr();
    vm.attach_current_thread(|env| -> jni::errors::Result<()> {
        let act = unsafe { JObject::from_raw(env, activity.cast()) };
        env.call_method(&act, name, jni_sig!("()V"), &[])?;
        Ok(())
    })
}

/// `CharonVpnService.nativeStart(fd, configPath): Boolean`
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_charon_v3_CharonVpnService_nativeStart<'l>(
    mut env: EnvUnowned<'l>,
    this: JObject<'l>,
    fd: c_int,
    config_path: JString<'l>,
) -> bool {
    env.with_env(|env| -> jni::errors::Result<bool> {
        let _ = VM.set(env.get_java_vm()?);
        serve();
        *SERVICE.lock().unwrap() = Some(Arc::new(env.new_global_ref(&this)?));
        let path = config_path.try_to_string(env)?;
        let config = match std::fs::read(&path) {
            Ok(c) => c,
            Err(e) => {
                set_status(format!("read {path}: {e}"));
                return Ok(false);
            }
        };
        let err = take(unsafe {
            CharonXrayStart(config.as_ptr().cast(), config.len() as c_int, fd, protect)
        });
        match &err {
            None => set_status(format!("xray running on fd {fd}")),
            Some(e) => set_status(format!("xray start failed: {e}")),
        }
        Ok(err.is_none())
    })
    .resolve::<LogErrorAndDefault>()
}

/// `CharonVpnService.nativeStop()`
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_charon_v3_CharonVpnService_nativeStop<'l>(
    _env: EnvUnowned<'l>,
    _this: JObject<'l>,
) {
    let err = take(unsafe { CharonXrayStop() });
    *SERVICE.lock().unwrap() = None;
    set_status(match err {
        None => "xray stopped".into(),
        Some(e) => format!("xray stop: {e}"),
    });
}

// ---------------------------------------------------------------------------
// R8: the VPN runs in its own process (`:vpn`), the UI process is disposable.
// The `:vpn` process serves Status and Throughput events as framed protobuf on
// an abstract unix socket; only our own uid may connect. The UI process reads
// them and reconnects on its own, so a fresh UI finds the live tunnel.

use charon_core::proto::{Envelope, Event, Phase, Status, Throughput, envelope, event};
use std::os::android::net::SocketAddrExt;
use std::os::fd::AsRawFd;
use std::os::unix::net::{SocketAddr, UnixListener, UnixStream};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const SOCKET: &[u8] = b"app.charon.v3.core";

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64
}

fn event(kind: event::Kind) -> Envelope {
    Envelope {
        protocol_version: 1,
        payload: Some(envelope::Payload::Event(Event { kind: Some(kind) })),
        ..Default::default()
    }
}

/// The phase and when it began, shared by every connection.
static PHASE: Mutex<(Phase, i64)> = Mutex::new((Phase::Idle, 0));

fn status() -> Status {
    let phase = if traffic().is_some() {
        Phase::Up
    } else {
        Phase::Idle
    };
    let mut p = PHASE.lock().unwrap();
    if p.0 != phase || p.1 == 0 {
        *p = (phase, now_ms());
    }
    Status {
        phase: phase as i32,
        phase_since_ms: p.1,
        service_now_ms: now_ms(),
        ..Default::default()
    }
}

fn peer_uid(s: &UnixStream) -> Option<u32> {
    let mut cred: libc::ucred = unsafe { std::mem::zeroed() };
    let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    let r = unsafe {
        libc::getsockopt(
            s.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&mut cred as *mut libc::ucred).cast(),
            &mut len,
        )
    };
    (r == 0).then_some(cred.uid)
}

/// Starts the event server once per `:vpn` process.
fn serve() {
    static STARTED: OnceLock<()> = OnceLock::new();
    STARTED.get_or_init(|| {
        let listener = match SocketAddr::from_abstract_name(SOCKET)
            .and_then(|a| UnixListener::bind_addr(&a))
        {
            Ok(l) => l,
            Err(e) => return log::error!("core socket: {e}"),
        };
        std::thread::spawn(move || {
            for conn in listener.incoming().flatten() {
                if peer_uid(&conn) != Some(unsafe { libc::getuid() }) {
                    log::warn!("core socket: refused a client of another uid");
                    continue;
                }
                std::thread::spawn(move || push(conn));
            }
        });
    });
}

/// Sends Status and Throughput every second until the UI goes away.
fn push(mut conn: UnixStream) {
    let mut prev = traffic().unwrap_or_default();
    let mut at = std::time::Instant::now();
    loop {
        let now = traffic().unwrap_or_default();
        let secs = at.elapsed().as_secs_f64().max(0.001);
        let bps = |a: i64, b: i64| ((a - b).max(0) as f64 / secs) as u64;
        let tp = Throughput {
            down_bps: bps(now.1, prev.1),
            up_bps: bps(now.0, prev.0),
            at_ms: now_ms(),
        };
        (prev, at) = (now, std::time::Instant::now());
        let sent = charon_core::ipc::write(&mut conn, &event(event::Kind::StatusChanged(status())))
            .and_then(|_| charon_core::ipc::write(&mut conn, &event(event::Kind::Throughput(tp))));
        if sent.is_err() {
            return;
        }
        std::thread::sleep(Duration::from_secs(1));
    }
}

/// What the UI process last heard from the `:vpn` process.
#[derive(Default, Clone)]
pub struct Remote {
    pub connected: bool,
    pub status: Option<Status>,
    pub throughput: Option<Throughput>,
}

pub static REMOTE: Mutex<Remote> = Mutex::new(Remote {
    connected: false,
    status: None,
    throughput: None,
});

/// UI process: follows the `:vpn` process, reconnecting every second.
pub fn watch(ctx: eframe::egui::Context) {
    std::thread::spawn(move || {
        loop {
            if let Ok(mut s) =
                SocketAddr::from_abstract_name(SOCKET).and_then(|a| UnixStream::connect_addr(&a))
            {
                REMOTE.lock().unwrap().connected = true;
                while let Ok(env) = charon_core::ipc::read(&mut s) {
                    if let Some(envelope::Payload::Event(Event { kind: Some(k) })) = env.payload {
                        let mut r = REMOTE.lock().unwrap();
                        match k {
                            event::Kind::StatusChanged(st) => r.status = Some(st),
                            event::Kind::Throughput(t) => r.throughput = Some(t),
                            _ => {}
                        }
                    }
                    ctx.request_repaint();
                }
            }
            *REMOTE.lock().unwrap() = Remote::default();
            ctx.request_repaint();
            std::thread::sleep(Duration::from_secs(1));
        }
    });
}
