//! Per server byte counting, billing period resets in the device's local time
//! zone, and the normal, amber and red levels. Ported from `v2/core/quota`. The
//! time zone and the time are passed in.

use crate::proto::{CountsMode, Quota, QuotaLevel, Server};
use jiff::{Timestamp, ToSpan, civil::Date, tz::TimeZone};
use std::collections::HashMap;

pub const BYTES_PER_GB: u64 = 1_000_000_000;

/// The counters of every server on this device.
pub struct Tracker {
    zone: TimeZone,
    counters: HashMap<String, Quota>,
}

impl Tracker {
    /// `saved` is what the store kept from the last run.
    pub fn new(zone: TimeZone, saved: HashMap<String, Quota>) -> Self {
        Self {
            zone,
            counters: saved,
        }
    }

    pub fn counters(&self) -> &HashMap<String, Quota> {
        &self.counters
    }

    /// Adds the bytes seen since the last call, starts a new counter when the
    /// billing period has rolled over, and returns the updated snapshot.
    pub fn add(&mut self, server: &Server, bytes_in: u64, bytes_out: u64, now_ms: i64) -> Quota {
        let plan = server.quota.unwrap_or_default();
        let (start, reset) = billing_bounds(now_ms, plan.billing_day, &self.zone);

        let q = self.counters.entry(server.id.clone()).or_default();
        if q.resets_at_ms == 0 || now_ms >= q.resets_at_ms {
            *q = Quota {
                server_id: server.id.clone(),
                ..Default::default()
            };
        }
        q.period_start_ms = start;
        q.resets_at_ms = reset;
        q.bytes_in = q.bytes_in.saturating_add(bytes_in);
        q.bytes_out = q.bytes_out.saturating_add(bytes_out);
        q.counted_bytes = if plan.counts() == CountsMode::CountsInAndOut {
            q.bytes_in.saturating_add(q.bytes_out)
        } else {
            q.bytes_out
        };
        q.level = level(q.counted_bytes, plan.cap_gb) as i32;
        q.clone()
    }

    /// Deleting a server from the Config erases its counter on this device.
    pub fn prune(&mut self, servers: &[Server]) {
        self.counters
            .retain(|id, _| servers.iter().any(|s| s.id == *id));
    }
}

/// Amber from 80 percent, red at the cap. A cap of 0 means no cap.
pub fn level(counted_bytes: u64, cap_gb: u32) -> QuotaLevel {
    // u128: a huge cap or counter must not overflow.
    let cap = u128::from(cap_gb) * u128::from(BYTES_PER_GB);
    let counted = u128::from(counted_bytes);
    if cap == 0 {
        QuotaLevel::QuotaNormal
    } else if counted >= cap {
        QuotaLevel::QuotaRed
    } else if counted * 100 >= cap * 80 {
        QuotaLevel::QuotaAmber
    } else {
        QuotaLevel::QuotaNormal
    }
}

/// Start and end (the next reset) of the billing period that holds `now_ms`, as
/// local midnights in epoch milliseconds. A billing day past the end of a month
/// means the last day of that month. A day of 0 means 1.
pub fn billing_bounds(now_ms: i64, billing_day: u32, zone: &TimeZone) -> (i64, i64) {
    let day = billing_day.clamp(1, 31) as i8;
    let now = Timestamp::from_millisecond(now_ms).unwrap_or_default();
    let this_month = zone.to_datetime(now).date().first_of_month();

    // The billing day inside the month that starts at `first`, as an instant.
    let reset_in = |first: Date| {
        let date = first.saturating_add((day.min(first.days_in_month()) - 1).days());
        zone.to_timestamp(date.at(0, 0, 0, 0))
            .map_or(0, |t| t.as_millisecond())
    };
    let candidate = reset_in(this_month);
    if now_ms >= candidate {
        (candidate, reset_in(this_month.saturating_add(1.month())))
    } else {
        (reset_in(this_month.saturating_sub(1.month())), candidate)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::QuotaPlan;
    use jiff::civil::date;

    fn server(id: &str, cap_gb: u32, billing_day: u32, counts: CountsMode) -> Server {
        Server {
            id: id.into(),
            quota: Some(QuotaPlan {
                cap_gb,
                billing_day,
                counts: counts as i32,
            }),
            ..Default::default()
        }
    }

    fn at(d: Date, hour: i8, minute: i8, zone: &TimeZone) -> i64 {
        zone.to_timestamp(d.at(hour, minute, 0, 0))
            .unwrap()
            .as_millisecond()
    }

    #[test]
    fn thresholds_and_reset() {
        let zone = TimeZone::fixed(jiff::tz::offset(8));
        let mut t = Tracker::new(zone.clone(), HashMap::new());
        let s = server("SRV-01", 10, 15, CountsMode::CountsOutOnly);

        // 10 November is in the period from 15 October to 15 November.
        let now = at(date(2026, 11, 10), 12, 0, &zone);
        let q = t.add(&s, 5 * BYTES_PER_GB, 7 * BYTES_PER_GB, now);
        assert_eq!(q.counted_bytes, 7 * BYTES_PER_GB, "out only");
        assert_eq!(q.level(), QuotaLevel::QuotaNormal);
        assert_eq!(q.period_start_ms, at(date(2026, 10, 15), 0, 0, &zone));
        assert_eq!(q.resets_at_ms, at(date(2026, 11, 15), 0, 0, &zone));

        let q = t.add(&s, 0, BYTES_PER_GB, now + 1000);
        assert_eq!(q.level(), QuotaLevel::QuotaAmber, "80 percent");
        let q = t.add(&s, 0, 2 * BYTES_PER_GB, now + 2000);
        assert_eq!(q.level(), QuotaLevel::QuotaRed, "100 percent");

        let q = t.add(&s, 100, 200, at(date(2026, 11, 15), 0, 1, &zone));
        assert_eq!((q.bytes_in, q.bytes_out), (100, 200), "counter reset");
        assert_eq!(q.level(), QuotaLevel::QuotaNormal);
    }

    #[test]
    fn in_and_out_mode_and_prune() {
        let mut t = Tracker::new(TimeZone::UTC, HashMap::new());
        let one = server("SRV-01", 10, 31, CountsMode::CountsInAndOut);
        let two = server("SRV-02", 10, 1, CountsMode::CountsOutOnly);
        let now = at(date(2026, 2, 10), 0, 0, &TimeZone::UTC);

        let q = t.add(&one, 4 * BYTES_PER_GB, 4 * BYTES_PER_GB, now);
        assert_eq!(q.counted_bytes, 8 * BYTES_PER_GB);
        assert_eq!(q.level(), QuotaLevel::QuotaAmber);
        // February 2026 has 28 days, so billing day 31 means the 28th.
        assert_eq!(q.resets_at_ms, at(date(2026, 2, 28), 0, 0, &TimeZone::UTC));

        t.add(&two, 100, 200, now);
        t.prune(std::slice::from_ref(&one));
        assert!(t.counters().contains_key("SRV-01"));
        assert!(!t.counters().contains_key("SRV-02"));
    }

    #[test]
    fn periods_cross_the_year_and_the_reset_instant_starts_a_new_one() {
        let z = TimeZone::UTC;
        let ms = |y, m, d| at(date(y, m, d), 0, 0, &z);
        assert_eq!(
            billing_bounds(ms(2027, 1, 3), 5, &z),
            (ms(2026, 12, 5), ms(2027, 1, 5))
        );
        assert_eq!(
            billing_bounds(ms(2027, 1, 5), 5, &z),
            (ms(2027, 1, 5), ms(2027, 2, 5))
        );
        // 0 means 1, and a day past the end of the month is clamped.
        assert_eq!(billing_bounds(ms(2028, 2, 29), 0, &z).0, ms(2028, 2, 1));
        assert_eq!(billing_bounds(ms(2028, 2, 29), 99, &z).0, ms(2028, 2, 29));
    }
}
