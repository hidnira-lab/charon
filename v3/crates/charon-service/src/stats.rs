//! Byte counters of the tunnel adapter and the live throughput worked out from
//! them. Ported from `v2/platform/windows/stats`.

use charon_core::driver::{Sample, Stats};
use charon_core::proto::Throughput;
use std::io;

type ReadBytes = Box<dyn FnMut() -> io::Result<(u64, u64)> + Send>;

/// Turns cumulative counters into what changed since the last sample.
pub struct Reader {
    read: ReadBytes,
    prev: Option<Prev>,
}

#[derive(Clone, Copy)]
struct Prev {
    bytes_in: u64,
    bytes_out: u64,
    at_ms: i64,
}

impl Reader {
    /// `read` returns the cumulative (bytes in, bytes out) of the adapter.
    pub fn new(read: impl FnMut() -> io::Result<(u64, u64)> + Send + 'static) -> Self {
        Self {
            read: Box::new(read),
            prev: None,
        }
    }

    /// Reads the Windows adapter called `name` (`charon0` when empty).
    #[cfg(windows)]
    pub fn adapter(name: &str) -> Self {
        let name = if name.is_empty() { "charon0" } else { name }.to_string();
        Self::new(move || win::read_adapter_bytes(&name))
    }
}

impl Stats for Reader {
    /// The first sample, and the first after the adapter was made again (its
    /// counters went below the last reading), counts everything the adapter has
    /// carried so far and reports no speed. A failed read gives `None`.
    fn sample(&mut self, _server_id: &str, now_ms: i64) -> Option<Sample> {
        let (bytes_in, bytes_out) = (self.read)().ok()?;
        let now = Prev {
            bytes_in,
            bytes_out,
            at_ms: now_ms,
        };
        let prev = self.prev.replace(now);
        let Some(p) = prev.filter(|p| bytes_in >= p.bytes_in && bytes_out >= p.bytes_out) else {
            return Some(Sample {
                bytes_in,
                bytes_out,
                throughput: Some(Throughput {
                    at_ms: now_ms,
                    ..Default::default()
                }),
            });
        };
        let (din, dout) = (bytes_in - p.bytes_in, bytes_out - p.bytes_out);
        let dt = now_ms - p.at_ms;
        let bps = |d: u64| {
            if dt > 0 {
                (d as u128 * 8000 / dt as u128) as u64
            } else {
                0
            }
        };
        Some(Sample {
            bytes_in: din,
            bytes_out: dout,
            throughput: Some(Throughput {
                down_bps: bps(din),
                up_bps: bps(dout),
                at_ms: now_ms,
            }),
        })
    }

    fn reset(&mut self) {
        self.prev = None;
    }
}

#[cfg(windows)]
pub mod win {
    use std::io;
    use windows_sys::Win32::NetworkManagement::IpHelper::{
        ConvertInterfaceAliasToLuid, GetIfEntry2, MIB_IF_ROW2,
    };

    /// Cumulative (bytes in, bytes out) of the adapter whose name is `name`.
    pub fn read_adapter_bytes(name: &str) -> io::Result<(u64, u64)> {
        let wide: Vec<u16> = name.encode_utf16().chain([0]).collect();
        // SAFETY: zeroed is a valid NET_LUID and MIB_IF_ROW2 (plain integers);
        // `wide` is NUL terminated; the calls only write into what is passed.
        unsafe {
            let mut row: MIB_IF_ROW2 = std::mem::zeroed();
            let err = ConvertInterfaceAliasToLuid(wide.as_ptr(), &mut row.InterfaceLuid);
            if err != 0 {
                return Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    format!("interface {name:?} not found (error {err})"),
                ));
            }
            let err = GetIfEntry2(&mut row);
            if err != 0 {
                return Err(io::Error::other(format!(
                    "GetIfEntry2 for {name:?} failed: {err:#x}"
                )));
            }
            Ok((row.InOctets, row.OutOctets))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    fn reader(counters: &Arc<Mutex<io::Result<(u64, u64)>>>) -> Reader {
        let c = counters.clone();
        Reader::new(move || match &*c.lock().unwrap() {
            Ok(v) => Ok(*v),
            Err(e) => Err(io::Error::new(e.kind(), e.to_string())),
        })
    }

    fn set(c: &Arc<Mutex<io::Result<(u64, u64)>>>, v: (u64, u64)) {
        *c.lock().unwrap() = Ok(v);
    }

    #[test]
    fn the_first_sample_is_everything_so_far_and_then_only_what_changed() {
        let c = Arc::new(Mutex::new(Ok((1000, 2000))));
        let mut r = reader(&c);

        let s = r.sample("SRV-01", 10_000).unwrap();
        assert_eq!((s.bytes_in, s.bytes_out), (1000, 2000));
        assert_eq!(s.throughput.unwrap().down_bps, 0);

        // One second later: +125,000 bytes in is 1 Mbit/s, +250,000 out is 2 Mbit/s.
        set(&c, (126_000, 252_000));
        let s = r.sample("SRV-01", 11_000).unwrap();
        assert_eq!((s.bytes_in, s.bytes_out), (125_000, 250_000));
        let t = s.throughput.unwrap();
        assert_eq!(
            (t.down_bps, t.up_bps, t.at_ms),
            (1_000_000, 2_000_000, 11_000)
        );
    }

    #[test]
    fn counters_that_go_back_mean_a_new_adapter_and_start_over() {
        let c = Arc::new(Mutex::new(Ok((5000, 5000))));
        let mut r = reader(&c);
        r.sample("s", 0).unwrap();
        set(&c, (40, 70));
        let s = r.sample("s", 1000).unwrap();
        assert_eq!((s.bytes_in, s.bytes_out), (40, 70));
        assert_eq!(s.throughput.unwrap().up_bps, 0);
        // And the next one is a delta from the new baseline.
        set(&c, (140, 70));
        assert_eq!(r.sample("s", 2000).unwrap().bytes_in, 100);
    }

    #[test]
    fn reset_forgets_the_baseline() {
        let c = Arc::new(Mutex::new(Ok((10, 10))));
        let mut r = reader(&c);
        r.sample("s", 0).unwrap();
        r.reset();
        assert_eq!(r.sample("s", 1000).unwrap().bytes_in, 10);
    }

    #[test]
    fn a_failed_read_is_no_sample_and_keeps_the_baseline() {
        let c = Arc::new(Mutex::new(Ok((100, 100))));
        let mut r = reader(&c);
        r.sample("s", 0).unwrap();
        *c.lock().unwrap() = Err(io::ErrorKind::NotFound.into());
        assert!(r.sample("s", 1000).is_none());
        set(&c, (150, 100));
        assert_eq!(r.sample("s", 2000).unwrap().bytes_in, 50);
    }

    #[test]
    fn two_samples_at_the_same_instant_give_no_speed_instead_of_dividing_by_zero() {
        let c = Arc::new(Mutex::new(Ok((0, 0))));
        let mut r = reader(&c);
        r.sample("s", 500).unwrap();
        set(&c, (1000, 1000));
        let t = r.sample("s", 500).unwrap().throughput.unwrap();
        assert_eq!((t.down_bps, t.up_bps), (0, 0));
    }

    /// Any adapter of this machine can be read through the real Win32 call.
    #[cfg(windows)]
    #[test]
    fn real_windows_reads_an_adapter_and_refuses_one_that_does_not_exist() {
        // The loopback adapter is called "Loopback Pseudo-Interface 1" on Windows.
        let (_, _) = win::read_adapter_bytes("Loopback Pseudo-Interface 1")
            .expect("the loopback adapter should be readable");
        let e = win::read_adapter_bytes("charon-no-such-adapter").unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::NotFound);
    }
}
