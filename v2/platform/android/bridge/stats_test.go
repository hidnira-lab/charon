package bridge

import (
	"context"
	"errors"
	"sync"
	"testing"
	"time"

	charonv1 "github.com/hidnira-lab/charon/core/gen/charonv1"
	"github.com/hidnira-lab/charon/core/machine"
)

// Android does not let an app read /proc/net/dev (SELinux denies it), so the speed tiles and
// the monthly quota had no data. The byte counts now come from Xray itself, which runs in
// this process. These tests pin where the bytes come from and what is done with them.

func setXrayTraffic(t *testing.T, f func() (int64, int64, bool)) {
	t.Helper()
	old := xrayTraffic
	xrayTraffic = f
	t.Cleanup(func() { xrayTraffic = old })
}

func TestBackendsReadTheByteCountsOfXrayNotProc(t *testing.T) {
	setXrayTraffic(t, func() (int64, int64, bool) { return 4000, 900, true })
	for _, be := range []TunnelBackend{
		&XrayTunBackend{ProcNetDevPath: "/this/cannot/be/read"},
		&Tun2SocksBackend{ProcNetDevPath: "/this/cannot/be/read"},
	} {
		got, err := be.ReadStats("SRV-01")
		if err != nil {
			t.Fatalf("%s: %v", be.Name(), err)
		}
		if got.In != 4000 || got.Out != 900 {
			t.Errorf("%s: got in=%d out=%d, want in=4000 out=900", be.Name(), got.In, got.Out)
		}
	}
}

func TestNoRunningXrayIsAnErrorNotZeroBytes(t *testing.T) {
	setXrayTraffic(t, func() (int64, int64, bool) { return 0, 0, false })
	if _, err := (&XrayTunBackend{}).ReadStats("SRV-01"); err == nil {
		t.Fatal("ReadStats with no Xray instance returned no error; zero bytes would look like an idle tunnel")
	}
}

// scriptedBackend reports byte counts that the test sets.
type scriptedBackend struct {
	recordingBackend
	smu      sync.Mutex
	in, out  int64
	failRead bool
}

func (s *scriptedBackend) set(in, out int64) {
	s.smu.Lock()
	s.in, s.out = in, out
	s.smu.Unlock()
}

func (s *scriptedBackend) ReadStats(string) (*TrafficBytes, error) {
	s.smu.Lock()
	defer s.smu.Unlock()
	if s.failRead {
		return nil, errors.New("stats unavailable")
	}
	return &TrafficBytes{In: s.in, Out: s.out}, nil
}

func upBridge(t *testing.T, be *scriptedBackend) (*CoreBridge, *fakeEventSink) {
	t.Helper()
	sink := &fakeEventSink{}
	cb, err := NewCoreBridgeWithBackend(t.TempDir(), newFakeNativeHost(), be, "0.1.0", "25.10.15")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { cb.Stop() })
	cb.SetEventSink(sink)
	_, _ = cb.drv.SetConfig(sampleAndroidConfig())
	cb.OnTileTapped()
	waitPhase(t, cb, charonv1.Phase_PHASE_UP)
	cb.mu.Lock()
	cb.throughputSub = true
	cb.mu.Unlock()
	return cb, sink
}

// waitPhase waits for the phase and then for the state file that goes with it. The status
// changes first and the file is written by an effect after that: ending a test in between
// leaves a writer running in the data folder that the test is about to delete.
func waitPhase(t *testing.T, cb *CoreBridge, want charonv1.Phase) {
	t.Helper()
	connected := want == charonv1.Phase_PHASE_UP
	for deadline := time.Now().Add(3 * time.Second); time.Now().Before(deadline); time.Sleep(15 * time.Millisecond) {
		if cb.drv.Status().GetPhase() != want {
			continue
		}
		if saved, _ := cb.store.LoadSaved(); saved.Connected == connected {
			return
		}
	}
	t.Fatalf("phase never became %v with its state saved, it is %v", want, cb.drv.Status().GetPhase())
}

func (s *fakeEventSink) throughputs() []*charonv1.Throughput {
	s.mu.Lock()
	defer s.mu.Unlock()
	var out []*charonv1.Throughput
	for _, e := range s.events {
		if tp := e.GetThroughput(); tp != nil {
			out = append(out, tp)
		}
	}
	return out
}

func (s *fakeEventSink) quotaEvents() int {
	s.mu.Lock()
	defer s.mu.Unlock()
	n := 0
	for _, e := range s.events {
		if e.GetQuotaChanged() != nil {
			n++
		}
	}
	return n
}

func counted(cb *CoreBridge) uint64 {
	return cb.quotaTracker.Snapshot()["SRV-01"].GetCountedBytes()
}

func TestSamplingTurnsCountersIntoSpeedAndQuota(t *testing.T) {
	be := &scriptedBackend{}
	cb, sink := upBridge(t, be)

	// The first sample of a session: whatever Xray counted since it started is new traffic for
	// the quota, but it is not a speed.
	be.set(1000, 400)
	cb.sampleStatsAndLogs()
	if got := counted(cb); got != 1400 {
		t.Fatalf("after the first sample the quota counts %d bytes, want 1400", got)
	}
	tps := sink.throughputs()
	if len(tps) != 1 || tps[0].GetDownBps() != 0 || tps[0].GetUpBps() != 0 {
		t.Fatalf("first sample throughput = %v, want one sample with 0 bps", tps)
	}

	// One second later: 2000 bytes down and 500 up are 16000 and 4000 bits per second.
	be.set(3000, 900)
	cb.sampleStatsAndLogs()
	tps = sink.throughputs()
	if got := tps[len(tps)-1]; got.GetDownBps() != 16000 || got.GetUpBps() != 4000 {
		t.Errorf("throughput = down %d up %d, want 16000 and 4000", got.GetDownBps(), got.GetUpBps())
	}
	if got := counted(cb); got != 3900 {
		t.Errorf("quota counts %d bytes, want 3900 (1400 + 2500)", got)
	}
	if sink.quotaEvents() < 2 {
		t.Errorf("the UI got %d quota updates, want one per sample with traffic", sink.quotaEvents())
	}

	// A second with no traffic changes nothing in the quota and shows 0 bps.
	n := sink.quotaEvents()
	cb.sampleStatsAndLogs()
	if got := counted(cb); got != 3900 {
		t.Errorf("an idle second changed the quota to %d", got)
	}
	if sink.quotaEvents() != n {
		t.Error("an idle second sent a quota update")
	}
	tps = sink.throughputs()
	if got := tps[len(tps)-1]; got.GetDownBps() != 0 || got.GetUpBps() != 0 {
		t.Errorf("idle throughput = %d / %d, want 0 / 0", got.GetDownBps(), got.GetUpBps())
	}
}

func TestACounterThatStartsOverCountsTheNewBytesOnce(t *testing.T) {
	be := &scriptedBackend{}
	cb, _ := upBridge(t, be)
	be.set(5000, 1000)
	cb.sampleStatsAndLogs()
	before := counted(cb)

	// Xray was restarted by a retry: its counters begin again from zero.
	be.set(300, 100)
	cb.sampleStatsAndLogs()
	if got := counted(cb) - before; got != 400 {
		t.Errorf("after a restart of the counters %d new bytes were counted, want 400, not a negative or doubled number", got)
	}
}

func TestNothingIsCountedWhileTheTunnelIsNotUp(t *testing.T) {
	be := &scriptedBackend{}
	cb, _ := upBridge(t, be)
	be.set(1000, 1000)
	cb.sampleStatsAndLogs()
	before := counted(cb)

	cb.OnTileTapped() // Disconnect
	waitPhase(t, cb, charonv1.Phase_PHASE_IDLE)
	be.set(900000, 900000)
	cb.sampleStatsAndLogs()
	if got := counted(cb); got != before {
		t.Fatalf("bytes were counted while disconnected: %d, want %d", got, before)
	}

	// The next session starts from a clean baseline, so its first bytes count in full.
	cb.OnTileTapped() // Connect
	waitPhase(t, cb, charonv1.Phase_PHASE_UP)
	be.set(200, 100)
	cb.sampleStatsAndLogs()
	if got := counted(cb) - before; got != 300 {
		t.Errorf("the new session counted %d bytes, want 300", got)
	}
}

func TestAFailedReadChangesNothing(t *testing.T) {
	be := &scriptedBackend{}
	cb, sink := upBridge(t, be)
	be.set(1000, 1000)
	cb.sampleStatsAndLogs()
	before, n := counted(cb), len(sink.throughputs())

	be.smu.Lock()
	be.failRead = true
	be.smu.Unlock()
	cb.sampleStatsAndLogs()
	if counted(cb) != before || len(sink.throughputs()) != n {
		t.Error("a failed read changed the quota or sent a throughput sample")
	}

	// The read works again: only what was added since the last good read is counted.
	be.smu.Lock()
	be.failRead = false
	be.smu.Unlock()
	be.set(1500, 1200)
	cb.sampleStatsAndLogs()
	if got := counted(cb) - before; got != 700 {
		t.Errorf("after the failed read %d bytes were counted, want 700", got)
	}
}

// holdingVerifier passes only when the test lets it, so a check after a network change can be
// kept open while the byte counts are sampled.
type holdingVerifier struct{ release chan struct{} }

func (h holdingVerifier) Verify(ctx context.Context, srv *charonv1.Server, _ *charonv1.Config) (string, uint32, charonv1.FailureReason) {
	select {
	case <-h.release:
		return srv.GetAddress(), 38, charonv1.FailureReason_FAILURE_UNSPECIFIED
	case <-ctx.Done():
		return "", 0, charonv1.FailureReason_FAILURE_TCP_TIMEOUT
	}
}

// Xray keeps running while the session is checked again after a network change: Up becomes
// Verifying and then Up again, and its counters keep growing from where they were. The bytes
// of the session must not be counted a second time when it is Up again. On a real phone this
// counted 113 MB for 8 MB of traffic.
func TestAChecksInTheMiddleOfASessionDoesNotCountItTwice(t *testing.T) {
	be := &scriptedBackend{}
	cb, _ := upBridge(t, be)

	be.set(100_000, 40_000)
	cb.sampleStatsAndLogs()
	if got := counted(cb); got != 140_000 {
		t.Fatalf("before the check %d bytes are counted, want 140000", got)
	}

	// A network change: Up goes to Verifying and the check is held open.
	hold := holdingVerifier{release: make(chan struct{})}
	cb.SetVerifier(hold)
	cb.drv.HandleEvent(machine.Event{Type: machine.TimerFired, Timer: machine.TimerDebounce})
	waitPhaseNoSave(t, cb, charonv1.Phase_PHASE_VERIFYING)
	be.set(110_000, 44_000) // traffic during the check
	cb.sampleStatsAndLogs()

	close(hold.release)
	waitPhase(t, cb, charonv1.Phase_PHASE_UP)
	be.set(130_000, 50_000)
	cb.sampleStatsAndLogs()

	// Everything counted is what Xray carried: 130000 + 50000, once.
	if got := counted(cb); got != 180_000 {
		t.Fatalf("after the check %d bytes are counted, want 180000 (the session counted once, not %d times)", got, got/180_000+1)
	}
}

func waitPhaseNoSave(t *testing.T, cb *CoreBridge, want charonv1.Phase) {
	t.Helper()
	for deadline := time.Now().Add(3 * time.Second); time.Now().Before(deadline); time.Sleep(5 * time.Millisecond) {
		if cb.drv.Status().GetPhase() == want {
			return
		}
	}
	t.Fatalf("phase never became %v, it is %v", want, cb.drv.Status().GetPhase())
}
