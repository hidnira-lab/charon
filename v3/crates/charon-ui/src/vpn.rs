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
    let vm = unsafe { JavaVM::from_raw(app.vm_as_ptr().cast()) };
    let activity = app.activity_as_ptr();
    let res = vm.attach_current_thread(|env| -> jni::errors::Result<()> {
        let act = unsafe { JObject::from_raw(env, activity.cast()) };
        let name = if start {
            jni_str!("startVpn")
        } else {
            jni_str!("stopVpn")
        };
        env.call_method(&act, name, jni_sig!("()V"), &[])?;
        Ok(())
    });
    if let Err(e) = res {
        set_status(format!("request failed: {e}"));
    }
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
