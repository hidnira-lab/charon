//! A 2000 line ring of log lines per source, with secrets removed before a line
//! is stored, and subscribers that never block the writer. Ported from
//! `v2/core/logbuf`.

use crate::proto::{Config, LogBatch, LogLine, LogSource};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard};

pub const MAX_LINES: usize = 2000;

/// Calls the wake function whenever a line is queued. It must not block and
/// must not call back into the ring.
pub type Wake = Box<dyn Fn() + Send + Sync>;

pub struct Ring {
    source: LogSource,
    inner: Mutex<Inner>,
}

struct Inner {
    lines: VecDeque<LogLine>,
    next_seq: u64,
    redact: Vec<(String, &'static str, Option<String>)>,
    subs: Vec<Arc<Subscriber>>,
}

/// Queued lines for one listener. When it falls behind, the oldest lines are
/// dropped and counted, so the writer never waits for a slow UI.
pub struct Subscriber {
    source: LogSource,
    min_level: i32,
    max_queue: usize,
    pending: Mutex<Pending>,
    wake: Wake,
}

#[derive(Default)]
struct Pending {
    lines: VecDeque<LogLine>,
    dropped: u32,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    // A panic while holding a log lock must not take the service down with it.
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Ring {
    pub fn new(source: LogSource) -> Self {
        Self {
            source,
            inner: Mutex::new(Inner {
                lines: VecDeque::new(),
                next_seq: 1,
                redact: vec![],
                subs: vec![],
            }),
        }
    }

    /// Rebuilds the redaction table from the config, so UUIDs, Reality keys and
    /// short ids (and, in the core log, server addresses) never enter the ring.
    pub fn update_config_secrets(&self, cfg: &Config, extra: &[&str]) {
        let core = self.source == LogSource::CharonCore;
        let mut table = vec![];
        let mut add = |secret: &str, label: &'static str, own: Option<String>| {
            let s = secret.trim();
            if s.len() >= 4 {
                table.push((s.to_string(), label, own));
            }
        };
        for sv in &cfg.servers {
            let id = if sv.id.is_empty() { "SRV" } else { &sv.id };
            add(&sv.uuid, "[REDACTED-UUID]", None);
            if let Some(r) = &sv.reality {
                add(&r.public_key, "[REDACTED-KEY]", None);
                add(&r.short_id, "[REDACTED-SID]", None);
            }
            if core {
                add(&sv.address, "", Some(format!("[{id}]")));
            }
        }
        for s in extra {
            add(s, "[REDACTED]", None);
        }
        lock(&self.inner).redact = table;
    }

    /// Redacts, numbers and stores a line, and queues it for every subscriber.
    pub fn append(&self, level: i32, text: &str, at_ms: i64) -> LogLine {
        let mut g = lock(&self.inner);
        let mut clean = text.to_string();
        for (old, label, own) in &g.redact {
            clean = clean.replace(old.as_str(), own.as_deref().unwrap_or(label));
        }
        let line = LogLine {
            seq: g.next_seq,
            at_ms,
            level,
            text: clean,
        };
        g.next_seq += 1;
        if g.lines.len() == MAX_LINES {
            g.lines.pop_front();
        }
        g.lines.push_back(line.clone());
        for sub in &g.subs {
            sub.enqueue(&line);
        }
        line
    }

    /// The buffered lines at or above `min_level`, oldest first.
    pub fn lines(&self, min_level: i32) -> Vec<LogLine> {
        let g = lock(&self.inner);
        g.lines
            .iter()
            .filter(|l| l.level >= min_level)
            .cloned()
            .collect()
    }

    /// `max_queue` 0 means [`MAX_LINES`].
    pub fn subscribe(&self, min_level: i32, max_queue: usize, wake: Wake) -> Arc<Subscriber> {
        self.subscribe_with_history(min_level, max_queue, wake).0
    }

    /// Like [`Ring::subscribe`], and also returns the lines buffered so far. Both
    /// happen under one lock, so no line is missing or listed twice.
    pub fn subscribe_with_history(
        &self,
        min_level: i32,
        max_queue: usize,
        wake: Wake,
    ) -> (Arc<Subscriber>, Vec<LogLine>) {
        let sub = Arc::new(Subscriber {
            source: self.source,
            min_level,
            max_queue: if max_queue == 0 { MAX_LINES } else { max_queue },
            pending: Mutex::new(Pending::default()),
            wake,
        });
        let mut g = lock(&self.inner);
        g.subs.push(sub.clone());
        let history = g
            .lines
            .iter()
            .filter(|l| l.level >= min_level)
            .cloned()
            .collect();
        (sub, history)
    }

    pub fn unsubscribe(&self, sub: &Arc<Subscriber>) {
        lock(&self.inner).subs.retain(|s| !Arc::ptr_eq(s, sub));
    }
}

impl Subscriber {
    fn enqueue(&self, line: &LogLine) {
        if line.level < self.min_level {
            return;
        }
        {
            let mut p = lock(&self.pending);
            if p.lines.len() >= self.max_queue {
                p.lines.pop_front();
                p.dropped += 1;
            }
            p.lines.push_back(line.clone());
        }
        (self.wake)();
    }

    /// Everything queued so far, with the count of lines dropped since the
    /// last call, or `None` when there is nothing to report.
    pub fn drain(&self) -> Option<LogBatch> {
        let mut p = lock(&self.pending);
        if p.lines.is_empty() && p.dropped == 0 {
            return None;
        }
        Some(LogBatch {
            source: self.source as i32,
            lines: p.lines.drain(..).collect(),
            dropped: std::mem::take(&mut p.dropped),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::{LogLevel, Reality, Server};
    use std::sync::atomic::{AtomicUsize, Ordering};

    const INFO: i32 = LogLevel::Info as i32;
    const WARN: i32 = LogLevel::Warn as i32;

    fn noop() -> Wake {
        Box::new(|| {})
    }

    #[test]
    fn the_ring_keeps_the_newest_2000_and_hides_every_secret() {
        let ring = Ring::new(LogSource::CharonCore);
        let cfg = Config {
            servers: vec![Server {
                id: "SRV-01".into(),
                address: "192.0.2.10".into(),
                uuid: "00000000-0000-0000-0000-000000000001".into(),
                reality: Some(Reality {
                    public_key: "FIXTURE_SECRET_PUBKEY".into(),
                    short_id: "deadbeef".into(),
                    ..Default::default()
                }),
                ..Default::default()
            }],
            ..Default::default()
        };
        ring.update_config_secrets(&cfg, &["BEARER_TOKEN_XYZ"]);

        let line = ring.append(
            INFO,
            "dialing 192.0.2.10 with uuid 00000000-0000-0000-0000-000000000001 \
             key FIXTURE_SECRET_PUBKEY sid deadbeef tok BEARER_TOKEN_XYZ",
            1000,
        );
        for secret in [
            "192.0.2.10",
            "00000000-0000-0000-0000-000000000001",
            "FIXTURE_SECRET_PUBKEY",
            "deadbeef",
            "BEARER_TOKEN_XYZ",
        ] {
            assert!(
                !line.text.contains(secret),
                "{secret} leaked: {}",
                line.text
            );
        }
        assert!(line.text.contains("[SRV-01]"), "{}", line.text);

        for i in 2..=2500 {
            ring.append(INFO, &format!("line {i}"), i);
        }
        let lines = ring.lines(INFO);
        assert_eq!(lines.len(), MAX_LINES);
        assert_eq!(lines[0].seq, 501);
        assert_eq!(lines[MAX_LINES - 1].seq, 2500);
    }

    #[test]
    fn the_access_log_keeps_server_addresses_for_the_user() {
        // Only the core log hides addresses; Xray's access log is the user's
        // own traffic and the UI shows it as it is.
        let ring = Ring::new(LogSource::XrayAccess);
        let cfg = Config {
            servers: vec![Server {
                address: "192.0.2.10".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        ring.update_config_secrets(&cfg, &[]);
        assert_eq!(ring.append(INFO, "to 192.0.2.10", 1).text, "to 192.0.2.10");
    }

    #[test]
    fn a_slow_subscriber_loses_the_oldest_lines_and_is_told_how_many() {
        let ring = Ring::new(LogSource::XrayAccess);
        let sub = ring.subscribe(WARN, 3, noop());

        ring.append(INFO, "ignored info", 1);
        for i in 1..=5 {
            ring.append(WARN, &format!("warn {i}"), i);
        }
        let batch = sub.drain().unwrap();
        assert_eq!(batch.dropped, 2);
        let texts: Vec<_> = batch.lines.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(texts, ["warn 3", "warn 4", "warn 5"]);
        assert_eq!(batch.source, LogSource::XrayAccess as i32);
        assert!(sub.drain().is_none(), "drained once");
    }

    #[test]
    fn history_and_the_queue_never_overlap() {
        let ring = Ring::new(LogSource::CharonCore);
        ring.append(INFO, "old", 1);
        let (sub, history) = ring.subscribe_with_history(INFO, 0, noop());
        ring.append(INFO, "new", 2);
        assert_eq!(history.len(), 1);
        assert_eq!(history[0].text, "old");
        let batch = sub.drain().unwrap();
        assert_eq!(batch.lines.len(), 1);
        assert_eq!(batch.lines[0].text, "new");
    }

    #[test]
    fn a_subscriber_is_woken_per_line_and_forgotten_after_unsubscribe() {
        let ring = Ring::new(LogSource::CharonCore);
        let woken = Arc::new(AtomicUsize::new(0));
        let w = woken.clone();
        let sub = ring.subscribe(
            INFO,
            0,
            Box::new(move || {
                w.fetch_add(1, Ordering::SeqCst);
            }),
        );
        ring.append(INFO, "a", 1);
        ring.append(INFO, "b", 2);
        assert_eq!(woken.load(Ordering::SeqCst), 2);

        ring.unsubscribe(&sub);
        ring.append(INFO, "c", 3);
        assert_eq!(woken.load(Ordering::SeqCst), 2);
        assert_eq!(sub.drain().unwrap().lines.len(), 2);
    }
}
