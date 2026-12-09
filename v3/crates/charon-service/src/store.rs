//! What the service keeps in its data directory: the config (encrypted at rest),
//! the last session, and the per server quota counters. The files are the same
//! as the v2 Go service writes, so v3 reads a v2 install as it is
//! (`v2/platform/windows/store`).

use charon_core::driver::Store as DriverStore;
use charon_core::machine::Saved;
use charon_core::proto::{Config, Quota, Settings};
use prost::Message;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};

pub const FORMAT_VERSION: u32 = 1;
const MAGIC: &[u8; 4] = b"CHCF";

const CONFIG_FILE: &str = "config.dpapi";
const SAVED_FILE: &str = "saved.json";
const QUOTAS_FILE: &str = "quotas.json";

/// Encrypts the config at rest. On Windows it is DPAPI at machine scope, so the
/// LocalSystem service can read it at boot before any user has logged in.
pub trait Cipher {
    fn encrypt(&self, plain: &[u8]) -> Result<Vec<u8>, String>;
    fn decrypt(&self, sealed: &[u8]) -> Result<Vec<u8>, String>;
}

pub struct Store {
    dir: PathBuf,
    cipher: Box<dyn Cipher>,
}

impl Store {
    #[cfg(windows)]
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self::with_cipher(dir, Box::new(dpapi::MachineScope))
    }

    pub fn with_cipher(dir: impl Into<PathBuf>, cipher: Box<dyn Cipher>) -> Self {
        Self {
            dir: dir.into(),
            cipher,
        }
    }

    /// Deletes everything stored ("Erase all data on this device").
    pub fn wipe(&mut self) -> io::Result<()> {
        for name in [CONFIG_FILE, SAVED_FILE, QUOTAS_FILE] {
            match std::fs::remove_file(self.dir.join(name)) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
                _ => {}
            }
        }
        Ok(())
    }

    fn read(&self, name: &str) -> Result<Option<Vec<u8>>, String> {
        match std::fs::read(self.dir.join(name)) {
            Ok(b) => Ok(Some(b)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(format!("{name}: {e}")),
        }
    }

    fn write(&self, name: &str, data: &[u8]) -> Result<(), String> {
        atomic_write(&self.dir, name, data).map_err(|e| format!("{name}: {e}"))
    }
}

/// A new file is written beside the old one and renamed over it, so a crash
/// leaves the old file whole or the new file whole, never half of each.
fn atomic_write(dir: &Path, name: &str, data: &[u8]) -> io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let tmp = dir.join(format!("{name}.tmp"));
    std::fs::write(&tmp, data)?;
    std::fs::rename(&tmp, dir.join(name))
}

#[derive(Serialize, Deserialize)]
struct SavedDisk {
    format_version: u32,
    connected: bool,
    active_server_id: String,
}

#[derive(Serialize, Deserialize)]
struct QuotaDisk {
    server_id: String,
    bytes_out: u64,
    bytes_in: u64,
    counted_bytes: u64,
    level: i32,
    period_start_ms: i64,
    resets_at_ms: i64,
}

#[derive(Serialize, Deserialize)]
struct QuotasDisk {
    format_version: u32,
    items: Vec<QuotaDisk>,
}

impl DriverStore for Store {
    fn load_config(&mut self) -> Result<Option<Config>, String> {
        let Some(sealed) = self.read(CONFIG_FILE)? else {
            // A first run: kill switch and auto reconnect on, as in v2.
            return Ok(Some(Config {
                settings: Some(Settings {
                    kill_switch: true,
                    auto_reconnect: true,
                    allow_local_network: true,
                    ..Default::default()
                }),
                ..Default::default()
            }));
        };
        let plain = self.cipher.decrypt(&sealed)?;
        if plain.len() < 8 || &plain[..4] != MAGIC {
            return Err("invalid config header".into());
        }
        let ver = u32::from_be_bytes(plain[4..8].try_into().unwrap());
        if ver != FORMAT_VERSION {
            return Err(format!("unsupported config format version {ver}"));
        }
        Config::decode(&plain[8..])
            .map(Some)
            .map_err(|e| e.to_string())
    }

    fn save_config(&mut self, cfg: &Config) -> Result<(), String> {
        let mut plain = Vec::with_capacity(8 + cfg.encoded_len());
        plain.extend(MAGIC);
        plain.extend(FORMAT_VERSION.to_be_bytes());
        cfg.encode(&mut plain).map_err(|e| e.to_string())?;
        let sealed = self.cipher.encrypt(&plain)?;
        self.write(CONFIG_FILE, &sealed)
    }

    fn load_saved(&mut self) -> Result<Saved, String> {
        let Some(raw) = self.read(SAVED_FILE)? else {
            return Ok(Saved::default());
        };
        let d: SavedDisk = serde_json::from_slice(&raw).map_err(|e| e.to_string())?;
        Ok(Saved {
            connected: d.connected,
            active_server_id: d.active_server_id,
        })
    }

    fn save_saved(&mut self, saved: &Saved) -> Result<(), String> {
        let raw = serde_json::to_vec_pretty(&SavedDisk {
            format_version: FORMAT_VERSION,
            connected: saved.connected,
            active_server_id: saved.active_server_id.clone(),
        })
        .map_err(|e| e.to_string())?;
        self.write(SAVED_FILE, &raw)
    }

    fn load_quotas(&mut self) -> Result<HashMap<String, Quota>, String> {
        let Some(raw) = self.read(QUOTAS_FILE)? else {
            return Ok(HashMap::new());
        };
        let d: QuotasDisk = serde_json::from_slice(&raw).map_err(|e| e.to_string())?;
        Ok(d.items
            .into_iter()
            .map(|i| {
                (
                    i.server_id.clone(),
                    Quota {
                        server_id: i.server_id,
                        bytes_out: i.bytes_out,
                        bytes_in: i.bytes_in,
                        counted_bytes: i.counted_bytes,
                        level: i.level,
                        period_start_ms: i.period_start_ms,
                        resets_at_ms: i.resets_at_ms,
                    },
                )
            })
            .collect())
    }

    fn save_quotas(&mut self, quotas: &HashMap<String, Quota>) -> Result<(), String> {
        let mut items: Vec<_> = quotas
            .iter()
            .map(|(id, q)| QuotaDisk {
                server_id: id.clone(),
                bytes_out: q.bytes_out,
                bytes_in: q.bytes_in,
                counted_bytes: q.counted_bytes,
                level: q.level,
                period_start_ms: q.period_start_ms,
                resets_at_ms: q.resets_at_ms,
            })
            .collect();
        items.sort_by(|a, b| a.server_id.cmp(&b.server_id));
        let raw = serde_json::to_vec_pretty(&QuotasDisk {
            format_version: FORMAT_VERSION,
            items,
        })
        .map_err(|e| e.to_string())?;
        self.write(QUOTAS_FILE, &raw)
    }
}

#[cfg(windows)]
pub mod dpapi {
    use super::Cipher;
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_LOCAL_MACHINE, CRYPTPROTECT_UI_FORBIDDEN,
        CryptProtectData, CryptUnprotectData,
    };

    /// DPAPI with the machine key, no UI.
    pub struct MachineScope;

    const FLAGS: u32 = CRYPTPROTECT_LOCAL_MACHINE | CRYPTPROTECT_UI_FORBIDDEN;

    fn blob(b: &[u8]) -> CRYPT_INTEGER_BLOB {
        CRYPT_INTEGER_BLOB {
            cbData: b.len() as u32,
            pbData: b.as_ptr().cast_mut(),
        }
    }

    /// Copies the blob Windows allocated and frees it.
    unsafe fn take(out: CRYPT_INTEGER_BLOB) -> Vec<u8> {
        let v = unsafe { std::slice::from_raw_parts(out.pbData, out.cbData as usize) }.to_vec();
        unsafe { LocalFree(out.pbData.cast()) };
        v
    }

    impl Cipher for MachineScope {
        fn encrypt(&self, plain: &[u8]) -> Result<Vec<u8>, String> {
            let input = blob(plain);
            let mut out = CRYPT_INTEGER_BLOB {
                cbData: 0,
                pbData: std::ptr::null_mut(),
            };
            // SAFETY: `input` borrows `plain` for the call; on success `out` is
            // a LocalAlloc block that `take` copies and frees.
            unsafe {
                if CryptProtectData(
                    &input,
                    std::ptr::null(),
                    std::ptr::null(),
                    std::ptr::null(),
                    std::ptr::null(),
                    FLAGS,
                    &mut out,
                ) == 0
                {
                    return Err(format!(
                        "CryptProtectData: {}",
                        std::io::Error::last_os_error()
                    ));
                }
                Ok(take(out))
            }
        }

        fn decrypt(&self, sealed: &[u8]) -> Result<Vec<u8>, String> {
            if sealed.is_empty() {
                return Err("empty DPAPI ciphertext".into());
            }
            let input = blob(sealed);
            let mut out = CRYPT_INTEGER_BLOB {
                cbData: 0,
                pbData: std::ptr::null_mut(),
            };
            // SAFETY: as in `encrypt`.
            unsafe {
                if CryptUnprotectData(
                    &input,
                    std::ptr::null_mut(),
                    std::ptr::null(),
                    std::ptr::null(),
                    std::ptr::null(),
                    FLAGS,
                    &mut out,
                ) == 0
                {
                    return Err(format!(
                        "CryptUnprotectData: {}",
                        std::io::Error::last_os_error()
                    ));
                }
                Ok(take(out))
            }
        }
    }
}

#[cfg(test)]
mod tests;
