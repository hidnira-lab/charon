//! The calls into `fwpuclnt.dll`. Needs administrator rights or LocalSystem to
//! change anything. Ported from `v2/platform/windows/wfp/engine_windows.go`.

use super::{Action, Engine, FilterSpec, Layer};
use std::ffi::c_void;
use std::mem::zeroed;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{
    FWP_E_ALREADY_EXISTS, FWP_E_FILTER_NOT_FOUND, FWP_E_PROVIDER_NOT_FOUND,
    FWP_E_SUBLAYER_NOT_FOUND, HANDLE,
};
use windows_sys::Win32::NetworkManagement::IpHelper::ConvertInterfaceAliasToLuid;
use windows_sys::Win32::NetworkManagement::Ndis::NET_LUID_LH;
use windows_sys::Win32::NetworkManagement::WindowsFilteringPlatform as w;
use windows_sys::Win32::System::Rpc::RPC_C_AUTHN_WINNT;
use windows_sys::core::GUID;

/// Filter keys are `PROVIDER_BASE + index`. Every set is rebuilt from index 0,
/// and every index is deleted before a new set goes in.
const MAX_FILTERS: usize = 256;

/// Tags every WFP object of Charon. Same value as v2.
const PROVIDER: GUID = GUID::from_u128(0xc4a20701_8b4e_4d19_9a31_0000c4a20701);
/// The sublayer that holds the kill switch filters. Same value as v2.
const SUBLAYER: GUID = GUID::from_u128(0xc4a20702_8b4e_4d19_9a31_0000c4a20702);

fn filter_key(index: usize) -> GUID {
    GUID {
        data1: 0xc4a2_0710 + index as u32,
        data2: 0x8b4e,
        data3: 0x4d19,
        data4: [0x9a, 0x31, 0x00, 0x00, 0xc4, 0xa2, 0x07, 0x10],
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

fn check(rc: u32, what: &str) -> Result<(), String> {
    if rc == 0 {
        Ok(())
    } else {
        Err(format!("{what} failed: 0x{rc:08x}"))
    }
}

fn is(rc: u32, code: i32) -> bool {
    rc as i32 == code
}

/// The NET_LUID of the network adapter called `name`, for
/// [`super::WfpGate::set_tun_lookup`]. `None` while the adapter does not exist.
pub fn luid_by_name(name: &str) -> Option<u64> {
    let alias = wide(name);
    // SAFETY: `alias` is NUL terminated and outlives the call, `luid` is a plain
    // output struct.
    let luid = unsafe {
        let mut luid: NET_LUID_LH = zeroed();
        if ConvertInterfaceAliasToLuid(alias.as_ptr(), &mut luid) != 0 {
            return None;
        }
        luid.Value
    };
    Some(luid).filter(|v| *v != 0)
}

/// An open handle to the Base Filtering Engine.
struct Session(HANDLE);

impl Session {
    fn open() -> Result<Self, String> {
        let mut h: HANDLE = null_mut();
        // SAFETY: null server, session and identity mean the local engine with
        // the caller's own identity; `h` is an output.
        let rc = unsafe { w::FwpmEngineOpen0(null(), RPC_C_AUTHN_WINNT, null(), null(), &mut h) };
        check(rc, "FwpmEngineOpen0")?;
        Ok(Self(h))
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        // SAFETY: closes the handle opened above.
        unsafe { w::FwpmEngineClose0(self.0) };
    }
}

/// A transaction that is aborted unless it was committed, on every way out.
struct Txn<'a> {
    s: &'a Session,
    done: bool,
}

impl<'a> Txn<'a> {
    fn begin(s: &'a Session) -> Result<Self, String> {
        // SAFETY: a valid engine handle.
        check(
            unsafe { w::FwpmTransactionBegin0(s.0, 0) },
            "FwpmTransactionBegin0",
        )?;
        Ok(Self { s, done: false })
    }

    fn commit(mut self) -> Result<(), String> {
        // SAFETY: a valid engine handle with a transaction open.
        check(
            unsafe { w::FwpmTransactionCommit0(self.s.0) },
            "FwpmTransactionCommit0",
        )?;
        self.done = true;
        Ok(())
    }
}

impl Drop for Txn<'_> {
    fn drop(&mut self) {
        if !self.done {
            // SAFETY: a valid engine handle with a transaction open.
            unsafe { w::FwpmTransactionAbort0(self.s.0) };
        }
    }
}

fn delete_all_filters(s: &Session) -> Result<(), String> {
    for i in 0..MAX_FILTERS {
        let key = filter_key(i);
        // SAFETY: a valid engine handle and key.
        let rc = unsafe { w::FwpmFilterDeleteByKey0(s.0, &key) };
        if rc != 0 && !is(rc, FWP_E_FILTER_NOT_FOUND) {
            return Err(format!("FwpmFilterDeleteByKey0 failed: 0x{rc:08x}"));
        }
    }
    Ok(())
}

/// The Windows Filtering Platform itself.
pub struct RealEngine;

impl Engine for RealEngine {
    fn apply(&mut self, specs: &[FilterSpec]) -> Result<(), String> {
        if specs.len() > MAX_FILTERS {
            return Err(format!(
                "too many WFP filters ({} > {MAX_FILTERS})",
                specs.len()
            ));
        }
        let s = Session::open()?;
        let txn = Txn::begin(&s)?;
        delete_all_filters(&s)?;

        let mut name = wide("Charon VPN");
        let mut desc = wide("Charon Persistent Kill Switch Provider");
        // SAFETY: an all zero FWPM_PROVIDER0 is valid; the pointers stay alive
        // through the call.
        let mut provider: w::FWPM_PROVIDER0 = unsafe { zeroed() };
        provider.providerKey = PROVIDER;
        provider.displayData.name = name.as_mut_ptr();
        provider.displayData.description = desc.as_mut_ptr();
        provider.flags = w::FWPM_PROVIDER_FLAG_PERSISTENT;
        // SAFETY: valid handle, struct and null security descriptor.
        let rc = unsafe { w::FwpmProviderAdd0(s.0, &provider, null_mut()) };
        if rc != 0 && !is(rc, FWP_E_ALREADY_EXISTS) {
            return Err(format!("FwpmProviderAdd0 failed: 0x{rc:08x}"));
        }

        let mut name = wide("Charon Kill Switch Sublayer");
        let mut desc = wide("Charon Persistent WFP Filters");
        let mut provider_key = PROVIDER;
        // SAFETY: as above.
        let mut sub: w::FWPM_SUBLAYER0 = unsafe { zeroed() };
        sub.subLayerKey = SUBLAYER;
        sub.displayData.name = name.as_mut_ptr();
        sub.displayData.description = desc.as_mut_ptr();
        sub.flags = w::FWPM_SUBLAYER_FLAG_PERSISTENT;
        sub.providerKey = &mut provider_key;
        sub.weight = 0xFFF0;
        // SAFETY: valid handle, struct and null security descriptor.
        let rc = unsafe { w::FwpmSubLayerAdd0(s.0, &sub, null_mut()) };
        if rc != 0 && !is(rc, FWP_E_ALREADY_EXISTS) {
            return Err(format!("FwpmSubLayerAdd0 failed: 0x{rc:08x}"));
        }

        for (i, spec) in specs.iter().enumerate() {
            add_filter(&s, i, spec)?;
        }
        txn.commit()
    }

    fn remove_all(&mut self) -> Result<(), String> {
        let s = Session::open()?;
        let txn = Txn::begin(&s)?;
        delete_all_filters(&s)?;
        // SAFETY: a valid handle and key.
        let rc = unsafe { w::FwpmSubLayerDeleteByKey0(s.0, &SUBLAYER) };
        if rc != 0 && !is(rc, FWP_E_SUBLAYER_NOT_FOUND) {
            return Err(format!("FwpmSubLayerDeleteByKey0 failed: 0x{rc:08x}"));
        }
        // SAFETY: as above.
        let rc = unsafe { w::FwpmProviderDeleteByKey0(s.0, &PROVIDER) };
        if rc != 0 && !is(rc, FWP_E_PROVIDER_NOT_FOUND) {
            return Err(format!("FwpmProviderDeleteByKey0 failed: 0x{rc:08x}"));
        }
        txn.commit()
    }

    fn list(&mut self) -> Result<Vec<String>, String> {
        let s = Session::open()?;
        let mut found = Vec::new();
        for i in 0..MAX_FILTERS {
            let key = filter_key(i);
            let mut f: *mut w::FWPM_FILTER0 = null_mut();
            // SAFETY: a valid handle and key; `f` is an output.
            let rc = unsafe { w::FwpmFilterGetByKey0(s.0, &key, &mut f) };
            if rc != 0 || f.is_null() {
                continue;
            }
            // SAFETY: WFP returned a filter whose name is a NUL terminated string;
            // the filter is released once read.
            unsafe {
                let p = (*f).displayData.name;
                let mut text = String::new();
                if !p.is_null() {
                    let len = (0..).take_while(|n| *p.add(*n) != 0).count();
                    text = String::from_utf16_lossy(std::slice::from_raw_parts(p, len));
                }
                found.push(text);
                let mut raw = f.cast::<c_void>();
                w::FwpmFreeMemory0(&mut raw);
            }
        }
        Ok(found)
    }
}

fn condition(
    field: GUID,
    match_type: i32,
    data_type: i32,
    value: w::FWP_CONDITION_VALUE0_0,
) -> w::FWPM_FILTER_CONDITION0 {
    w::FWPM_FILTER_CONDITION0 {
        fieldKey: field,
        matchType: match_type,
        conditionValue: w::FWP_CONDITION_VALUE0 {
            r#type: data_type,
            Anonymous: value,
        },
    }
}

/// Frees an application id from `FwpmGetAppIdFromFileName0` when it goes away.
struct AppId(*mut w::FWP_BYTE_BLOB);

impl Drop for AppId {
    fn drop(&mut self) {
        let mut raw = self.0.cast::<c_void>();
        // SAFETY: the blob came from WFP, which owns the allocation.
        unsafe { w::FwpmFreeMemory0(&mut raw) };
    }
}

fn add_filter(s: &Session, index: usize, spec: &FilterSpec) -> Result<(), String> {
    use w::{
        FWP_BYTE_BLOB_TYPE, FWP_MATCH_EQUAL, FWP_MATCH_FLAGS_ALL_SET, FWP_UINT8, FWP_UINT16,
        FWP_UINT32, FWP_UINT64, FWP_V4_ADDR_MASK, FWP_V6_ADDR_MASK,
    };
    type V = w::FWP_CONDITION_VALUE0_0;

    // The condition values point at these, so they live until the filter is added.
    let mut luid = spec.tun_luid;
    let mut v4 = w::FWP_V4_ADDR_AND_MASK { addr: 0, mask: 0 };
    let mut v6 = w::FWP_V6_ADDR_AND_MASK {
        addr: [0; 16],
        prefixLength: 0,
    };
    let mut app: Option<AppId> = None;
    let mut conds: Vec<w::FWPM_FILTER_CONDITION0> = Vec::new();

    if luid != 0 {
        conds.push(condition(
            w::FWPM_CONDITION_IP_LOCAL_INTERFACE,
            FWP_MATCH_EQUAL,
            FWP_UINT64,
            V { uint64: &mut luid },
        ));
    }
    if spec.loopback {
        conds.push(condition(
            w::FWPM_CONDITION_FLAGS,
            FWP_MATCH_FLAGS_ALL_SET,
            FWP_UINT32,
            V {
                uint32: w::FWP_CONDITION_FLAG_IS_LOOPBACK,
            },
        ));
    }
    if spec.protocol != 0 {
        conds.push(condition(
            w::FWPM_CONDITION_IP_PROTOCOL,
            FWP_MATCH_EQUAL,
            FWP_UINT8,
            V {
                uint8: spec.protocol,
            },
        ));
    }
    if spec.local_port != 0 {
        conds.push(condition(
            w::FWPM_CONDITION_IP_LOCAL_PORT,
            FWP_MATCH_EQUAL,
            FWP_UINT16,
            V {
                uint16: spec.local_port,
            },
        ));
    }
    if spec.remote_port != 0 {
        conds.push(condition(
            w::FWPM_CONDITION_IP_REMOTE_PORT,
            FWP_MATCH_EQUAL,
            FWP_UINT16,
            V {
                uint16: spec.remote_port,
            },
        ));
    }
    if let Some(p) = spec.remote {
        match p.addr {
            std::net::IpAddr::V4(a) => {
                v4.addr = u32::from(a);
                v4.mask = u32::MAX
                    .checked_shl(32u32.saturating_sub(u32::from(p.bits)))
                    .unwrap_or(0);
                conds.push(condition(
                    w::FWPM_CONDITION_IP_REMOTE_ADDRESS,
                    FWP_MATCH_EQUAL,
                    FWP_V4_ADDR_MASK,
                    V {
                        v4AddrMask: &mut v4,
                    },
                ));
            }
            std::net::IpAddr::V6(a) => {
                v6.addr = a.octets();
                v6.prefixLength = p.bits;
                conds.push(condition(
                    w::FWPM_CONDITION_IP_REMOTE_ADDRESS,
                    FWP_MATCH_EQUAL,
                    FWP_V6_ADDR_MASK,
                    V {
                        v6AddrMask: &mut v6,
                    },
                ));
            }
        }
    }
    if let Some(path) = &spec.app_path {
        // A filter that was meant to match one program must never be added
        // without that condition: it would then permit EVERYTHING at its weight.
        // So a program WFP cannot resolve (not there, not readable) fails the set.
        let wpath = wide(path);
        let mut blob: *mut w::FWP_BYTE_BLOB = null_mut();
        // SAFETY: `wpath` is NUL terminated; `blob` is an output.
        let rc = unsafe { w::FwpmGetAppIdFromFileName0(wpath.as_ptr(), &mut blob) };
        if rc != 0 || blob.is_null() {
            return Err(format!(
                "FwpmGetAppIdFromFileName0({path}) failed: 0x{rc:08x}"
            ));
        }
        let id = app.insert(AppId(blob));
        conds.push(condition(
            w::FWPM_CONDITION_ALE_APP_ID,
            FWP_MATCH_EQUAL,
            FWP_BYTE_BLOB_TYPE,
            V { byteBlob: id.0 },
        ));
    }

    let mut name = wide(&spec.name);
    let mut provider_key = PROVIDER;
    // SAFETY: an all zero FWPM_FILTER0 is valid; fields are set below.
    let mut f: w::FWPM_FILTER0 = unsafe { zeroed() };
    f.filterKey = filter_key(index);
    f.displayData.name = name.as_mut_ptr();
    f.displayData.description = name.as_mut_ptr();
    f.flags = w::FWPM_FILTER_FLAG_PERSISTENT;
    f.providerKey = &mut provider_key;
    f.layerKey = match spec.layer {
        Layer::ConnectV4 => w::FWPM_LAYER_ALE_AUTH_CONNECT_V4,
        Layer::ConnectV6 => w::FWPM_LAYER_ALE_AUTH_CONNECT_V6,
    };
    f.subLayerKey = SUBLAYER;
    f.weight.r#type = FWP_UINT8;
    f.weight.Anonymous.uint8 = spec.weight;
    f.numFilterConditions = conds.len() as u32;
    if !conds.is_empty() {
        f.filterCondition = conds.as_mut_ptr();
    }
    f.action.r#type = match spec.action {
        Action::Block => w::FWP_ACTION_BLOCK,
        Action::Permit => w::FWP_ACTION_PERMIT,
    };

    let mut id = 0u64;
    // SAFETY: the filter and everything it points at (name, conditions, address
    // masks, LUID, app id) are alive until this call returns.
    let rc = unsafe { w::FwpmFilterAdd0(s.0, &f, null_mut(), &mut id) };
    check(rc, &format!("FwpmFilterAdd0({})", spec.name))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The keys are the contract with v2 and with the release tool: a set left by
    /// one must be removed by the other.
    #[test]
    fn keys_are_the_ones_v2_uses() {
        assert_eq!(
            format!(
                "{:08x}-{:04x}-{:04x}",
                PROVIDER.data1, PROVIDER.data2, PROVIDER.data3
            ),
            "c4a20701-8b4e-4d19"
        );
        assert_eq!(PROVIDER.data4, [0x9a, 0x31, 0, 0, 0xc4, 0xa2, 0x07, 0x01]);
        assert_eq!(SUBLAYER.data1, 0xc4a20702);
        assert_eq!(SUBLAYER.data4, [0x9a, 0x31, 0, 0, 0xc4, 0xa2, 0x07, 0x02]);
        assert_eq!(filter_key(0).data1, 0xc4a20710);
        assert_eq!(filter_key(255).data1, 0xc4a20710 + 255);
        assert_eq!(
            filter_key(3).data4,
            [0x9a, 0x31, 0, 0, 0xc4, 0xa2, 0x07, 0x10]
        );
    }

    #[test]
    fn a_missing_adapter_has_no_luid() {
        assert_eq!(luid_by_name("charon-no-such-adapter"), None);
    }

    #[test]
    fn the_loopback_adapter_has_a_luid_when_present() {
        // Every Windows install has one; its name varies by language, so only
        // check that a lookup of a real name is not mistaken for "missing".
        if let Some(l) = luid_by_name("Loopback Pseudo-Interface 1") {
            assert_ne!(l, 0);
        }
    }
}
