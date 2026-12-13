//! The named pipe `\\.\pipe\charon`: who may open it, and the connections.
//! Ported from `v2/platform/windows/pipe/sddl_windows.go`.
//!
//! The pipe is opened for overlapped I/O. A synchronous pipe handle serializes
//! its operations, so the pending read of a client would block every write to
//! it. Each operation waits for its own event and for the connection's stop
//! event, which is how [`Conn::close`] ends a blocked read.

use super::{Conn, Server};
use std::ffi::c_void;
use std::io;
use std::ptr::{null, null_mut};
use std::sync::Arc;
use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_BROKEN_PIPE, ERROR_IO_PENDING, ERROR_NO_DATA, ERROR_PIPE_CONNECTED,
    ERROR_PIPE_NOT_CONNECTED, GetLastError, HANDLE, INVALID_HANDLE_VALUE, LocalFree, WAIT_OBJECT_0,
};
use windows_sys::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
};
use windows_sys::Win32::Security::{
    GetTokenInformation, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER,
    TokenUser,
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED, PIPE_ACCESS_DUPLEX, ReadFile, WriteFile,
};
use windows_sys::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, GetNamedPipeClientProcessId, PIPE_READMODE_BYTE,
    PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
};
use windows_sys::Win32::System::Threading::{
    CreateEventW, GetCurrentProcess, INFINITE, OpenProcess, OpenProcessToken,
    PROCESS_QUERY_LIMITED_INFORMATION, SetEvent, WaitForMultipleObjects,
};

pub const DEFAULT_PIPE_NAME: &str = r"\\.\pipe\charon";
const LOCAL_SYSTEM_SID: &str = "S-1-5-18";
const BUFFER: u32 = 64 * 1024;

/// A kernel handle, closed on drop. Handles can be used from any thread.
struct Handle(HANDLE);

// SAFETY: a handle is only an identifier; the kernel serializes its use.
unsafe impl Send for Handle {}
unsafe impl Sync for Handle {}

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: the handle is owned and closed once.
        unsafe { CloseHandle(self.0) };
    }
}

fn os_error() -> io::Error {
    io::Error::last_os_error()
}

fn event() -> io::Result<Handle> {
    // Manual reset, not signaled.
    // SAFETY: plain call; the result is checked.
    let h = unsafe { CreateEventW(null(), 1, 0, null()) };
    if h.is_null() {
        return Err(os_error());
    }
    Ok(Handle(h))
}

fn aborted() -> io::Error {
    io::Error::new(io::ErrorKind::ConnectionAborted, "connection closed")
}

/// Waits for an overlapped operation that was just started, or for `stop`.
/// When stopped, the operation is cancelled and waited for, so the buffer and
/// the OVERLAPPED are not in use any more when this returns.
///
/// # Safety
/// `ov` is the OVERLAPPED passed to the call that returned `started`, and `h`
/// is the handle of that call.
unsafe fn finish(h: HANDLE, ov: &mut OVERLAPPED, started: i32, stop: HANDLE) -> io::Result<u32> {
    let mut n = 0;
    unsafe {
        if started == 0 {
            let e = GetLastError();
            if e != ERROR_IO_PENDING {
                return Err(io::Error::from_raw_os_error(e as i32));
            }
            let waits = [ov.hEvent, stop];
            if WaitForMultipleObjects(2, waits.as_ptr(), 0, INFINITE) != WAIT_OBJECT_0 {
                CancelIoEx(h, ov);
                GetOverlappedResult(h, ov, &mut n, 1);
                return Err(aborted());
            }
        }
        if GetOverlappedResult(h, ov, &mut n, 0) == 0 {
            return Err(os_error());
        }
    }
    Ok(n)
}

/// One client connection of the pipe.
pub struct PipeConn {
    h: Handle,
    stop: Handle,
}

impl PipeConn {
    fn new(h: Handle) -> io::Result<Self> {
        Ok(Self { h, stop: event()? })
    }

    /// The process id of the client at the other end.
    pub fn client_pid(&self) -> io::Result<u32> {
        let mut pid = 0;
        // SAFETY: a valid pipe handle and an out pointer.
        if unsafe { GetNamedPipeClientProcessId(self.h.0, &mut pid) } == 0 {
            return Err(os_error());
        }
        Ok(pid)
    }
}

impl Conn for PipeConn {
    fn read(&self, buf: &mut [u8]) -> io::Result<usize> {
        let ev = event()?;
        // SAFETY: zeroed is a valid OVERLAPPED; `finish` outlives nothing it uses.
        let mut ov: OVERLAPPED = unsafe { std::mem::zeroed() };
        ov.hEvent = ev.0;
        let len = buf.len().min(BUFFER as usize) as u32;
        // SAFETY: `buf` and `ov` stay alive until `finish` returns.
        let r = unsafe {
            let started = ReadFile(self.h.0, buf.as_mut_ptr().cast(), len, null_mut(), &mut ov);
            finish(self.h.0, &mut ov, started, self.stop.0)
        };
        match r {
            Ok(n) => Ok(n as usize),
            // The client closed its end: end of stream.
            Err(e)
                if matches!(
                    e.raw_os_error().map(|c| c as u32),
                    Some(ERROR_BROKEN_PIPE | ERROR_PIPE_NOT_CONNECTED)
                ) =>
            {
                Ok(0)
            }
            Err(e) => Err(e),
        }
    }

    fn write_all(&self, mut buf: &[u8]) -> io::Result<()> {
        while !buf.is_empty() {
            let ev = event()?;
            // SAFETY: as in `read`.
            let mut ov: OVERLAPPED = unsafe { std::mem::zeroed() };
            ov.hEvent = ev.0;
            let len = buf.len().min(BUFFER as usize) as u32;
            // SAFETY: `buf` and `ov` stay alive until `finish` returns.
            let r = unsafe {
                let started = WriteFile(self.h.0, buf.as_ptr().cast(), len, null_mut(), &mut ov);
                finish(self.h.0, &mut ov, started, self.stop.0)
            };
            match r {
                Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
                Ok(n) => buf = &buf[n as usize..],
                Err(e) if e.raw_os_error() == Some(ERROR_NO_DATA as i32) => {
                    return Err(io::ErrorKind::BrokenPipe.into());
                }
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }

    fn close(&self) {
        // SAFETY: a valid event handle.
        unsafe { SetEvent(self.stop.0) };
    }
}

/// The client end of the pipe, for the window. Overlapped like the server end,
/// so a waiting read does not hold up a write. The anonymous level is all the
/// server needs, and gives nothing to a process that squats on the name.
pub fn connect(pipe_name: &str) -> io::Result<PipeConn> {
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::IntoRawHandle;
    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(FILE_FLAG_OVERLAPPED)
        .security_qos_flags(0)
        .open(pipe_name)?;
    PipeConn::new(Handle(file.into_raw_handle()))
}

/// `D:P(A;;GA;;;SY)(A;;GA;;;BA)` plus read and write for the installing user.
pub fn pipe_sddl(user_sid: &str) -> Result<String, String> {
    let sid = user_sid.trim();
    if sid.is_empty() {
        return Ok("D:P(A;;GA;;;SY)(A;;GA;;;BA)".into());
    }
    if !is_sid(sid) {
        return Err(format!("invalid Windows SID {sid:?}"));
    }
    Ok(format!("D:P(A;;GA;;;SY)(A;;GA;;;BA)(A;;GRGW;;;{sid})"))
}

/// `S-1-` and at least two more numbers.
fn is_sid(s: &str) -> bool {
    let Some(rest) = s.strip_prefix("S-1-") else {
        return false;
    };
    let parts: Vec<_> = rest.split('-').collect();
    parts.len() >= 2
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
}

/// A security descriptor made from SDDL text.
struct SecurityDescriptor(PSECURITY_DESCRIPTOR);

// SAFETY: owned memory that is only read after it is built.
unsafe impl Send for SecurityDescriptor {}

impl SecurityDescriptor {
    fn from_sddl(sddl: &str) -> io::Result<Self> {
        let wide: Vec<u16> = sddl.encode_utf16().chain([0]).collect();
        let mut sd = null_mut();
        // SAFETY: `wide` is NUL terminated; on success `sd` is LocalAlloc memory.
        let ok = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                wide.as_ptr(),
                1,
                &mut sd,
                null_mut(),
            )
        };
        if ok == 0 {
            return Err(os_error());
        }
        Ok(Self(sd))
    }
}

impl Drop for SecurityDescriptor {
    fn drop(&mut self) {
        // SAFETY: allocated by the call in `from_sddl`.
        unsafe { LocalFree(self.0) };
    }
}

/// Accepts connections on the pipe. An instance is always waiting for the next
/// client, so there is no gap in which the pipe name does not exist.
pub struct Listener {
    name: Vec<u16>,
    sd: SecurityDescriptor,
    next: Option<Handle>,
    stop: Arc<Handle>,
}

/// Ends [`Listener::accept`].
#[derive(Clone)]
pub struct Stopper(Arc<Handle>);

impl Stopper {
    pub fn stop(&self) {
        // SAFETY: a valid event handle.
        unsafe { SetEvent(self.0.0) };
    }
}

impl Listener {
    /// Creates the first instance with FILE_FLAG_FIRST_PIPE_INSTANCE, so this
    /// fails when another process already owns the name.
    pub fn bind(pipe_name: &str, installing_user_sid: &str) -> io::Result<Self> {
        let name = if pipe_name.is_empty() {
            DEFAULT_PIPE_NAME
        } else {
            pipe_name
        };
        let sddl = pipe_sddl(installing_user_sid)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
        let mut l = Self {
            name: name.encode_utf16().chain([0]).collect(),
            sd: SecurityDescriptor::from_sddl(&sddl)?,
            next: None,
            stop: Arc::new(event()?),
        };
        l.next = Some(l.create_instance(true)?);
        Ok(l)
    }

    pub fn stopper(&self) -> Stopper {
        Stopper(self.stop.clone())
    }

    fn create_instance(&self, first: bool) -> io::Result<Handle> {
        let sa = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: self.sd.0,
            bInheritHandle: 0,
        };
        let mut open = PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED;
        if first {
            open |= FILE_FLAG_FIRST_PIPE_INSTANCE;
        }
        // SAFETY: `name` is NUL terminated and `sa` lives through the call.
        let h = unsafe {
            CreateNamedPipeW(
                self.name.as_ptr(),
                open,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                PIPE_UNLIMITED_INSTANCES,
                BUFFER,
                BUFFER,
                0,
                &sa,
            )
        };
        if h == INVALID_HANDLE_VALUE {
            return Err(os_error());
        }
        Ok(Handle(h))
    }

    /// Waits for the next client. `None` after the [`Stopper`] was used.
    pub fn accept(&mut self) -> io::Result<Option<PipeConn>> {
        let h = match self.next.take() {
            Some(h) => h,
            None => self.create_instance(false)?,
        };
        let ev = event()?;
        // SAFETY: zeroed is a valid OVERLAPPED.
        let mut ov: OVERLAPPED = unsafe { std::mem::zeroed() };
        ov.hEvent = ev.0;
        // SAFETY: `ov` stays alive until the wait below is over.
        unsafe {
            let started = ConnectNamedPipe(h.0, &mut ov);
            if started == 0 {
                let e = GetLastError();
                if e == ERROR_IO_PENDING {
                    let waits = [ev.0, self.stop.0];
                    if WaitForMultipleObjects(2, waits.as_ptr(), 0, INFINITE) != WAIT_OBJECT_0 {
                        let mut n = 0;
                        CancelIoEx(h.0, &ov);
                        GetOverlappedResult(h.0, &ov, &mut n, 1);
                        return Ok(None);
                    }
                    let mut n = 0;
                    if GetOverlappedResult(h.0, &ov, &mut n, 0) == 0 {
                        return Err(os_error());
                    }
                } else if e != ERROR_PIPE_CONNECTED {
                    // A client that was already waiting is a success too.
                    return Err(io::Error::from_raw_os_error(e as i32));
                }
            }
        }
        self.next = Some(self.create_instance(false)?);
        PipeConn::new(h).map(Some)
    }
}

/// The user SID of the process `proc`, as `S-1-5-...`.
fn process_sid(proc: HANDLE) -> io::Result<String> {
    let mut tok = null_mut();
    // SAFETY: an out pointer; the token handle is closed below.
    if unsafe { OpenProcessToken(proc, TOKEN_QUERY, &mut tok) } == 0 {
        return Err(os_error());
    }
    let tok = Handle(tok);
    let mut len = 0;
    // SAFETY: the first call only asks for the size.
    unsafe { GetTokenInformation(tok.0, TokenUser, null_mut(), 0, &mut len) };
    // A buffer of u64 is aligned for TOKEN_USER.
    let mut buf = vec![0u64; (len as usize).div_ceil(8).max(1)];
    // SAFETY: `buf` holds `len` bytes.
    if unsafe { GetTokenInformation(tok.0, TokenUser, buf.as_mut_ptr().cast(), len, &mut len) } == 0
    {
        return Err(os_error());
    }
    // SAFETY: the call filled `buf` with a TOKEN_USER whose SID points into it.
    let sid = unsafe { (*buf.as_ptr().cast::<TOKEN_USER>()).User.Sid };
    let mut wide = null_mut();
    // SAFETY: on success `wide` is LocalAlloc memory with a NUL terminated string.
    unsafe {
        if ConvertSidToStringSidW(sid, &mut wide) == 0 {
            return Err(os_error());
        }
        let mut n = 0;
        while *wide.add(n) != 0 {
            n += 1;
        }
        let s = String::from_utf16_lossy(std::slice::from_raw_parts(wide, n));
        LocalFree(wide.cast::<c_void>());
        Ok(s)
    }
}

/// The SID of the user this process runs as.
pub fn current_user_sid() -> io::Result<String> {
    // SAFETY: the pseudo handle of the current process is always valid.
    process_sid(unsafe { GetCurrentProcess() })
}

/// Accepts the client only when its process runs as LocalSystem or as
/// `allowed_user_sid` (D9: one user per machine).
///
/// It reads the token of the client process instead of impersonating the
/// client, because the UI opens the pipe with the anonymous impersonation level,
/// which gives the server no token to look at.
pub fn verify_client(conn: &PipeConn, allowed_user_sid: &str) -> Result<(), String> {
    let pid = conn
        .client_pid()
        .map_err(|e| format!("GetNamedPipeClientProcessId: {e}"))?;
    // SAFETY: plain call; the result is checked.
    let proc = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if proc.is_null() {
        return Err(format!("OpenProcess({pid}): {}", os_error()));
    }
    let proc = Handle(proc);
    let sid = process_sid(proc.0).map_err(|e| format!("client token: {e}"))?;
    if sid == LOCAL_SYSTEM_SID
        || (!allowed_user_sid.is_empty() && sid.eq_ignore_ascii_case(allowed_user_sid))
    {
        Ok(())
    } else {
        Err(format!("unauthorized pipe client SID {sid}"))
    }
}

/// Accepts clients until the listener is stopped. A client that fails the
/// check is dropped without a word. `refused` is told why.
pub fn serve(
    mut listener: Listener,
    server: &Server,
    allowed_user_sid: &str,
    refused: impl Fn(&str),
) -> io::Result<()> {
    while let Some(conn) = listener.accept()? {
        match verify_client(&conn, allowed_user_sid) {
            Ok(()) => server.serve_conn(Arc::new(conn)),
            Err(why) => refused(&why),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
