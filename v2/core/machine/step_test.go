package machine

import (
	"reflect"
	"testing"

	charonv1 "github.com/hidnira-lab/charon/core/gen/charonv1"
)

func testConfig() *charonv1.Config {
	return &charonv1.Config{
		Servers: []*charonv1.Server{
			{Id: "SRV-01", Quota: &charonv1.QuotaPlan{CapGb: 100}},
			{Id: "SRV-02"},
		},
		ChosenServerId: "SRV-01",
		Settings:       &charonv1.Settings{KillSwitch: true, AutoReconnect: true},
	}
}

// Step is a pure function: it must never change the state it was given. If it
// did, two callers sharing a state would see each other's moves.
func TestStepDoesNotChangeItsInput(t *testing.T) {
	events := []Event{
		{Type: Connect}, {Type: Disconnect}, {Type: XrayStarted}, {Type: XrayExited},
		{Type: VerifyOk, EgressAddress: "192.0.2.10"}, {Type: VerifyFailed},
		{Type: TimerFired, Timer: TimerRetry}, {Type: NetworkChanged}, {Type: SystemResumed},
		{Type: MoveTo, ServerID: "SRV-02"}, {Type: RetryNow}, {Type: ServiceStarted},
		{Type: QuotaUpdated, ServerID: "SRV-01", CountedBytes: 90_000_000_000},
		{Type: SettingsChanged, Settings: &charonv1.Settings{}},
	}
	phases := []charonv1.Phase{phIdle, phStarting, phVerifying, phUp, phRetrying, phSwitching, phStopping, phBlocked}
	for _, p := range phases {
		for _, e := range events {
			s := New(testConfig(), Saved{Connected: true, ActiveServerID: "SRV-02"})
			s.Phase, s.Active, s.EverUp = p, "SRV-01", true
			before := s
			Step(s, e, 1000)
			if !reflect.DeepEqual(before, s) {
				t.Fatalf("Step changed its input in phase %v on %s", p, e.Type)
			}
		}
	}
}

// An input that makes no sense in the current phase is ignored: same state,
// no effects.
func TestImpossibleInputIsIgnored(t *testing.T) {
	s := New(testConfig(), Saved{})
	got, fx := Step(s, Event{Type: VerifyOk}, 0) // Idle cannot verify anything
	if !reflect.DeepEqual(s, got) || len(fx) != 0 {
		t.Fatalf("expected no change, got phase %v and %d effects", got.Phase, len(fx))
	}
}

// Connect with no chosen server must not start anything. The UI shows "No server".
func TestConnectWithoutServerDoesNothing(t *testing.T) {
	s := New(&charonv1.Config{}, Saved{})
	got, fx := Step(s, Event{Type: Connect}, 0)
	if got.Phase != phIdle || len(fx) != 0 {
		t.Fatalf("phase %v, %d effects", got.Phase, len(fx))
	}
}

// The latency on Home is measured again while Up. A result that arrives in any other phase
// belongs to a session that is gone or not yet verified, and must not change what Home shows.
func TestLatencyMeasuredOnlyCountsWhileUp(t *testing.T) {
	for _, p := range []charonv1.Phase{phIdle, phStarting, phVerifying, phRetrying, phSwitching, phStopping, phBlocked} {
		s := New(testConfig(), Saved{})
		s.Phase, s.Active, s.LatencyMs = p, "SRV-01", 77
		got, fx := Step(s, Event{Type: LatencyMeasured, LatencyMs: 300}, 1000)
		if got.LatencyMs != 77 || len(fx) != 0 {
			t.Errorf("phase %v: latency became %d with %d effects, want it left at 77", p, got.LatencyMs, len(fx))
		}
	}
	s := New(testConfig(), Saved{})
	s.Phase, s.Active, s.LatencyMs = phUp, "SRV-01", 77
	got, fx := Step(s, Event{Type: LatencyMeasured, LatencyMs: 300}, 1000)
	if got.LatencyMs != 300 || len(fx) != 0 || got.Phase != phUp {
		t.Errorf("Up: latency %d, %d effects, phase %v; want 300, none, Up", got.LatencyMs, len(fx), got.Phase)
	}
}

// A session that ends does not leave its latency on Home for the next one to show.
func TestLatencyIsForgottenWhenTheSessionEnds(t *testing.T) {
	s := New(testConfig(), Saved{})
	s.Phase, s.Active, s.EverUp, s.LatencyMs = phUp, "SRV-01", true, 140
	got, _ := Step(s, Event{Type: Disconnect}, 1000)
	got, _ = Step(got, Event{Type: XrayStopped}, 1100)
	if got.Phase != phIdle {
		t.Fatalf("phase %v, want Idle", got.Phase)
	}
	if got.Status(1200).GetLatencyMs() != 0 {
		t.Errorf("Idle shows latency %d, want 0", got.Status(1200).GetLatencyMs())
	}
}
