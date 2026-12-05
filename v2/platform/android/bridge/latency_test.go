package bridge

import (
	"context"
	"net"
	"sync/atomic"
	"testing"
	"time"

	charonv1 "github.com/hidnira-lab/charon/core/gen/charonv1"
)

// The latency tile showed one number for the whole session: the time of the request that
// verified the tunnel (2 to 4 seconds on a mobile network). The bridge now measures a TCP
// connect to the server every few seconds while Up, through a socket kept out of the tunnel.

func TestTheBridgeMeasuresTheLatencyWhileUp(t *testing.T) {
	be := &scriptedBackend{}
	sink := &fakeEventSink{}
	cb, err := NewCoreBridgeWithBackend(t.TempDir(), newFakeNativeHost(), be, "0.1.0", "25.10.15")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { cb.Stop() })
	cb.SetEventSink(sink)

	var dials atomic.Int32
	var lastAddr atomic.Value
	cb.latencyEvery = 10 * time.Millisecond
	cb.latencyDial = func(_ context.Context, network, addr string) (net.Conn, error) {
		dials.Add(1)
		lastAddr.Store(addr)
		time.Sleep(25 * time.Millisecond) // a server 25 ms away
		c, s := net.Pipe()
		s.Close()
		return c, nil
	}
	if err := cb.Start(false); err != nil {
		t.Fatal(err)
	}
	_, _ = cb.drv.SetConfig(sampleAndroidConfig())

	time.Sleep(100 * time.Millisecond)
	if dials.Load() != 0 {
		t.Fatalf("the latency was measured %d times before connecting", dials.Load())
	}

	cb.OnTileTapped()
	waitPhase(t, cb, charonv1.Phase_PHASE_UP)
	start := time.Now()
	for cb.drv.Status().GetLatencyMs() == 0 || cb.drv.Status().GetLatencyMs() > 1000 {
		if time.Since(start) > 3*time.Second {
			t.Fatalf("the latency never became a measured one, it is %d", cb.drv.Status().GetLatencyMs())
		}
		time.Sleep(5 * time.Millisecond)
	}
	got := cb.drv.Status().GetLatencyMs()
	if got < 25 || got > 500 {
		t.Errorf("latency %d ms, want about 25", got)
	}
	if addr, _ := lastAddr.Load().(string); addr != "198.51.100.10:443" {
		t.Errorf("measured %q, want the address and port of the active server", addr)
	}

	cb.OnTileTapped() // Disconnect
	waitPhase(t, cb, charonv1.Phase_PHASE_IDLE)
	n := dials.Load()
	time.Sleep(120 * time.Millisecond)
	if dials.Load() != n {
		t.Errorf("it kept measuring after the disconnect (%d more connects)", dials.Load()-n)
	}
}
