//! Does a server answer ping? Through the ICMP helper of Windows
//! (`IcmpSendEcho`), which needs no raw socket and no administrator rights. The
//! verifier asks after check 1 failed, to tell an address that answers ping but
//! no TCP (likely blocked here) from one that answers nothing. Ported from
//! `v2/platform/windows/icmp`.

use std::net::IpAddr;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
use windows_sys::Win32::NetworkManagement::IpHelper::{
    ICMP_ECHO_REPLY, IP_SUCCESS, IcmpCloseHandle, IcmpCreateFile, IcmpSendEcho,
};

/// Echoes tried in one call: one reply is enough.
const TRIES: u32 = 2;

/// True when `ip` answered one of two echoes within `timeout` in all. Only IPv4
/// is asked; any other address, or a helper that fails, counts as no answer.
/// It has the shape of `verify::Ping`.
pub fn answers(ip: IpAddr, timeout: Duration) -> bool {
    let ip = match ip {
        IpAddr::V4(v4) => v4,
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => v4,
            None => return false,
        },
    };
    // SAFETY: plain call; the result is checked.
    let h = unsafe { IcmpCreateFile() };
    if h == INVALID_HANDLE_VALUE || h.is_null() {
        return false;
    }
    // The address as IPAddr wants it: the bytes in network order, as they sit in memory.
    let dest = u32::from_ne_bytes(ip.octets());
    let payload = *b"charon";
    let deadline = Instant::now() + timeout;
    let mut found = false;
    for i in 0..TRIES {
        let left = deadline.saturating_duration_since(Instant::now());
        let wait = left / (TRIES - i);
        if wait.is_zero() {
            break;
        }
        // The reply holds an ICMP_ECHO_REPLY, the echoed data and room for an
        // ICMP error. A u64 buffer is aligned for the struct.
        let mut reply = [0u64; 32];
        // SAFETY: both buffers outlive the call and their sizes are passed.
        let n = unsafe {
            IcmpSendEcho(
                h,
                dest,
                payload.as_ptr().cast(),
                payload.len() as u16,
                std::ptr::null(),
                reply.as_mut_ptr().cast(),
                std::mem::size_of_val(&reply) as u32,
                wait.as_millis().max(1) as u32,
            )
        };
        if n > 0 {
            // SAFETY: a successful call wrote an ICMP_ECHO_REPLY at the start.
            let r = unsafe { &*(reply.as_ptr().cast::<ICMP_ECHO_REPLY>()) };
            // A TTL expired or unreachable error also fills the buffer: only a
            // success from the address we asked is an answer.
            if r.Status == IP_SUCCESS && r.Address == dest {
                found = true;
                break;
            }
        }
    }
    // SAFETY: closes the handle opened above.
    unsafe { IcmpCloseHandle(h) };
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loopback_always_answers() {
        assert!(answers(
            "127.0.0.1".parse().unwrap(),
            Duration::from_secs(3)
        ));
    }

    #[test]
    fn a_silent_address_gives_up_within_the_time_given() {
        let t = Instant::now();
        // TEST-NET-1 is never routed.
        if answers("192.0.2.1".parse().unwrap(), Duration::from_millis(1500)) {
            eprintln!(
                "skipped: an adapter here answers ping for every address (another VPN's TUN)"
            );
            return;
        }
        assert!(
            t.elapsed() < Duration::from_secs(3),
            "took {:?}",
            t.elapsed()
        );
    }

    #[test]
    fn ipv6_is_no_answer_not_a_failure() {
        assert!(!answers(
            "2001:db8::1".parse().unwrap(),
            Duration::from_secs(1)
        ));
        // An IPv4 mapped address is asked as IPv4.
        assert!(answers(
            "::ffff:127.0.0.1".parse().unwrap(),
            Duration::from_secs(3)
        ));
    }

    #[test]
    fn no_time_left_means_no_echo_is_sent() {
        let t = Instant::now();
        assert!(!answers("192.0.2.1".parse().unwrap(), Duration::ZERO));
        assert!(t.elapsed() < Duration::from_millis(500));
    }
}
