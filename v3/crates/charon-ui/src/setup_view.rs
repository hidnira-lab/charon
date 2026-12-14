//! The first run as data: its steps, how far the ferry has come, the ghost's
//! mood and what the four checks say. Ported from v2 (`setup_flow.dart`).

use charon_core::proto::FailureReason;

/// The order is the order of the flow, so "back" can be told from "forward".
/// Permissions belong to the phone and Restore waits for sync, so neither is
/// here yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Step {
    Welcome,
    Server,
    Safety,
    Yours,
    Connect,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Ready,
    Verifying,
    Connected,
    Unreachable,
}

/// The five stops of the crossing, 0 to 5.
pub fn stop(step: Step, phase: Phase) -> usize {
    match step {
        Step::Welcome => 0,
        Step::Server => 1,
        Step::Safety => 2,
        Step::Yours => 3,
        Step::Connect if phase == Phase::Connected => 5,
        Step::Connect => 4,
    }
}

/// How far the ferry is across, 0 to 1.
pub fn progress(step: Step, phase: Phase) -> f32 {
    match (step, phase) {
        (Step::Connect, Phase::Unreachable) => 0.52,
        (Step::Connect, Phase::Verifying) => 0.86,
        _ => stop(step, phase) as f32 / 5.0,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    Todo,
    Current,
    Done,
}

/// The four entries of the stepper at `stop`.
pub fn marks(stop: usize) -> [Mark; 4] {
    std::array::from_fn(|i| {
        if stop == 5 || stop > i + 1 {
            Mark::Done
        } else if stop == i + 1 {
            Mark::Current
        } else {
            Mark::Todo
        }
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mood {
    Happy,
    Focused,
    Neutral,
    Worried,
}

pub fn mood(step: Step, phase: Phase, server_error: bool) -> Mood {
    match step {
        Step::Welcome | Step::Yours => Mood::Happy,
        Step::Server if server_error => Mood::Worried,
        Step::Server | Step::Safety => Mood::Focused,
        Step::Connect => match phase {
            Phase::Ready => Mood::Neutral,
            Phase::Verifying => Mood::Focused,
            Phase::Connected => Mood::Happy,
            Phase::Unreachable => Mood::Worried,
        },
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Check {
    Queued,
    Running,
    Ok,
    Failed,
    Skipped,
}

/// The four checks: reach, handshake, egress and DNS. The core reports one
/// failure, not one result per check, so a failure at a check means the ones
/// before it passed and the ones after it never ran. While verifying it does
/// not say which one it is on, so no progress is claimed past the first.
pub fn checks(phase: Phase, failure: FailureReason) -> [Check; 4] {
    match phase {
        Phase::Ready => [Check::Queued; 4],
        Phase::Verifying => [Check::Running, Check::Queued, Check::Queued, Check::Queued],
        Phase::Connected => [Check::Ok; 4],
        Phase::Unreachable => {
            let at = match failure {
                FailureReason::FailureRealityHandshake => 1,
                FailureReason::FailureEgressMismatch => 2,
                FailureReason::FailureDnsNotTunnelled => 3,
                // A timeout, a refused config or anything else did not get past
                // reaching it.
                _ => 0,
            };
            std::array::from_fn(|i| match i.cmp(&at) {
                std::cmp::Ordering::Less => Check::Ok,
                std::cmp::Ordering::Equal => Check::Failed,
                std::cmp::Ordering::Greater => Check::Skipped,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ferry_only_arrives_when_connected() {
        assert_eq!(progress(Step::Welcome, Phase::Ready), 0.0);
        assert_eq!(progress(Step::Connect, Phase::Ready), 0.8);
        assert_eq!(progress(Step::Connect, Phase::Unreachable), 0.52);
        assert_eq!(progress(Step::Connect, Phase::Connected), 1.0);
        assert_eq!(marks(0), [Mark::Todo; 4]);
        assert_eq!(
            marks(2),
            [Mark::Done, Mark::Current, Mark::Todo, Mark::Todo]
        );
        assert_eq!(marks(5), [Mark::Done; 4]);
    }

    #[test]
    fn checks_after_the_failed_one_never_ran() {
        use Check::*;
        assert_eq!(
            checks(Phase::Unreachable, FailureReason::FailureEgressMismatch),
            [Ok, Ok, Failed, Skipped]
        );
        assert_eq!(
            checks(Phase::Unreachable, FailureReason::FailureLikelyBlocked),
            [Failed, Skipped, Skipped, Skipped]
        );
        assert_eq!(
            checks(Phase::Verifying, FailureReason::FailureUnspecified),
            [Running, Queued, Queued, Queued]
        );
    }
}
