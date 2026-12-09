//! Reads the adapters with `GetAdaptersAddresses`.

use super::Snapshot;
use std::fmt::Write;
use std::net::{Ipv4Addr, Ipv6Addr};
use windows_sys::Win32::Foundation::ERROR_BUFFER_OVERFLOW;
use windows_sys::Win32::NetworkManagement::IpHelper::{
    GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER, GAA_FLAG_SKIP_MULTICAST, GetAdaptersAddresses,
    IP_ADAPTER_ADDRESSES_LH,
};
use windows_sys::Win32::NetworkManagement::Ndis::IfOperStatusUp;
use windows_sys::Win32::Networking::WinSock::{AF_INET, AF_INET6, AF_UNSPEC};

const IF_TYPE_SOFTWARE_LOOPBACK: u32 = 24;

/// The adapters now. `tun_name` is the TUN adapter: it is looked for, and left
/// out of the signature. `None` when Windows cannot list them.
pub fn snapshot(tun_name: &str) -> Option<Snapshot> {
    let flags = GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
    // The list is a chain of variable sized records. A u64 buffer is aligned for
    // them. The size needed can grow between two calls, so ask again.
    let mut len: u32 = 16 * 1024;
    let mut buf: Vec<u64>;
    let mut tries = 0;
    loop {
        buf = vec![0; (len as usize).div_ceil(8)];
        // SAFETY: `buf` holds `len` bytes; Windows writes at most that and sets
        // `len` to what it needs when that is more.
        let rc = unsafe {
            GetAdaptersAddresses(
                u32::from(AF_UNSPEC),
                flags,
                std::ptr::null(),
                buf.as_mut_ptr().cast(),
                &mut len,
            )
        };
        match rc {
            0 => break,
            ERROR_BUFFER_OVERFLOW if tries < 3 => tries += 1,
            _ => return None,
        }
    }

    let mut snap = Snapshot {
        tun_present: false,
        sig: String::new(),
    };
    let mut cur = buf.as_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
    // SAFETY: every pointer followed below was written by the call above into
    // `buf`, which outlives this loop; each chain ends in null.
    while let Some(a) = unsafe { cur.as_ref() } {
        cur = a.Next;
        let up = a.OperStatus == IfOperStatusUp;
        let name = unsafe { wide_to_string(a.FriendlyName) };
        if name.eq_ignore_ascii_case(tun_name) {
            snap.tun_present |= up;
            continue;
        }
        if !up || a.IfType == IF_TYPE_SOFTWARE_LOOPBACK {
            continue;
        }
        snap.sig.push_str(&name);
        let mut u = a.FirstUnicastAddress;
        while let Some(addr) = unsafe { u.as_ref() } {
            u = addr.Next;
            let sa = addr.Address;
            if sa.lpSockaddr.is_null() || sa.iSockaddrLength <= 0 {
                continue;
            }
            let bytes = unsafe {
                std::slice::from_raw_parts(sa.lpSockaddr.cast::<u8>(), sa.iSockaddrLength as usize)
            };
            if let Some(ip) = ip_of(bytes) {
                let _ = write!(snap.sig, ":{ip}/{}", addr.OnLinkPrefixLength);
            }
        }
        snap.sig.push(';');
    }
    Some(snap)
}

/// The address in a `SOCKADDR_IN` or `SOCKADDR_IN6`, read by offset: the family
/// is the first two bytes, an IPv4 address starts at byte 4 and an IPv6 address
/// at byte 8.
fn ip_of(sa: &[u8]) -> Option<String> {
    let family = u16::from_ne_bytes(sa.get(..2)?.try_into().ok()?);
    if family == AF_INET {
        let b: [u8; 4] = sa.get(4..8)?.try_into().ok()?;
        Some(Ipv4Addr::from(b).to_string())
    } else if family == AF_INET6 {
        let b: [u8; 16] = sa.get(8..24)?.try_into().ok()?;
        Some(Ipv6Addr::from(b).to_string())
    } else {
        None
    }
}

/// # Safety
/// `p` is null or points at a NUL terminated UTF-16 string.
unsafe fn wide_to_string(p: *const u16) -> String {
    if p.is_null() {
        return String::new();
    }
    let mut n = 0;
    // SAFETY: the caller promises the string ends with a NUL.
    unsafe {
        while *p.add(n) != 0 {
            n += 1;
        }
        String::from_utf16_lossy(std::slice::from_raw_parts(p, n))
    }
}
