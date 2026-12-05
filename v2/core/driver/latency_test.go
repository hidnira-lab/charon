package driver

import (
	"context"
	"sync/atomic"
	"testing"
	"time"

	charonv1 "github.com/hidnira-lab/charon/core/gen/charonv1"
	"github.com/hidnira-lab/charon/core/machine"
)

func upDriver(t *testing.T) (*Driver, *fakeEnv) {
	t.Helper()
	cfg := &charonv1.Config{
		Version: 1,
		Servers: []*charonv1.Server{{
			Id: "SRV-01", Address: "192.0.2.10", Port: 443,
			Protocol: charonv1.Protocol_PROTOCOL_VLESS_REALITY,
		}},
		ChosenServerId: "SRV-01",
		Settings:       &charonv1.Settings{KillSwitch: true, AutoReconnect: true, AllowLocalNetwork: true},
	}
	env := &fakeEnv{cfg: cfg}
	drv := New(cfg, machine.Saved{}, Deps{Gate: env, Tunnel: env, Store: env, Clock: env, Notifier: env})
	drv.HandleEvent(machine.Event{Type: machine.Connect})
	drv.HandleEvent(machine.Event{Type: machine.XrayStarted})
	drv.HandleEvent(machine.Event{Type: machine.VerifyOk, EgressAddress: "192.0.2.10", LatencyMs: 2208})
	if st := drv.Status(); st.GetPhase() != charonv1.Phase_PHASE_UP || st.GetLatencyMs() != 2208 {
		t.Fatalf("not Up with the verification latency: %v", st)
	}
	return drv, env
}

func waitFor(t *testing.T, what string, ok func() bool) {
	t.Helper()
	for deadline := time.Now().Add(3 * time.Second); time.Now().Before(deadline); time.Sleep(5 * time.Millisecond) {
		if ok() {
			return
		}
	}
	t.Fatalf("timed out waiting for %s", what)
}

func TestProbeLatencyReplacesTheNumberWhileUp(t *testing.T) {
	drv, _ := upDriver(t)
	// Each measurement waits for the value that the test hands it, so no value can come and go
	// between two looks at the status.
	feed := make(chan uint32)
	ctx, cancel := context.WithCancel(context.Background())
	done := make(chan struct{})
	go func() {
		defer close(done)
		drv.ProbeLatency(ctx, 5*time.Millisecond, func(ctx context.Context, srv *charonv1.Server) uint32 {
			if srv.GetId() != "SRV-01" {
				t.Errorf("measured server %q, want the active one", srv.GetId())
			}
			select {
			case v := <-feed:
				return v
			case <-ctx.Done():
				return 0
			}
		})
	}()
	for _, step := range []struct {
		measured uint32
		what     string
	}{
		{140, "the first measurement replaces the latency of the verification (2208)"},
		{95, "the next measurement replaces that"},
		{0, "a failed measurement shows as unknown, not as the old value"},
		{77, "the next success brings the number back"},
	} {
		feed <- step.measured
		want := step.measured
		waitFor(t, step.what, func() bool { return drv.Status().GetLatencyMs() == want })
	}
	cancel()
	select {
	case <-done:
	case <-time.After(2 * time.Second):
		t.Fatal("ProbeLatency did not return after its context ended")
	}
}

func TestProbeLatencyDoesNotMeasureUnlessUp(t *testing.T) {
	cfg := &charonv1.Config{Servers: []*charonv1.Server{{Id: "SRV-01", Address: "192.0.2.10", Port: 443}}, ChosenServerId: "SRV-01"}
	env := &fakeEnv{cfg: cfg}
	drv := New(cfg, machine.Saved{}, Deps{Gate: env, Tunnel: env, Store: env, Clock: env, Notifier: env})
	var calls atomic.Int32
	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()
	go drv.ProbeLatency(ctx, 5*time.Millisecond, func(context.Context, *charonv1.Server) uint32 { calls.Add(1); return 50 })
	time.Sleep(120 * time.Millisecond)
	if calls.Load() != 0 {
		t.Fatalf("it measured %d times while Idle, which would connect to a server nobody is using", calls.Load())
	}
}

// A measurement that finishes after the session ended belongs to that session: it must not show
// on Home as the latency of the next one.
func TestProbeLatencyDropsTheResultOfASessionThatEnded(t *testing.T) {
	drv, _ := upDriver(t)
	started := make(chan struct{})
	release := make(chan struct{})
	var once atomic.Bool
	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()
	go drv.ProbeLatency(ctx, 5*time.Millisecond, func(context.Context, *charonv1.Server) uint32 {
		if once.CompareAndSwap(false, true) {
			close(started)
			<-release
			return 500
		}
		return 0
	})
	<-started
	drv.HandleEvent(machine.Event{Type: machine.Disconnect})
	drv.HandleEvent(machine.Event{Type: machine.XrayStopped})
	if drv.Status().GetPhase() != charonv1.Phase_PHASE_IDLE {
		t.Fatalf("phase %v, want Idle", drv.Status().GetPhase())
	}
	close(release)
	time.Sleep(100 * time.Millisecond)
	if got := drv.Status().GetLatencyMs(); got != 0 {
		t.Errorf("Idle shows latency %d from the session that ended, want 0", got)
	}
}
