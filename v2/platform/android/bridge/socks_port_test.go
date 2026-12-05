package bridge

import (
	"encoding/json"
	"fmt"
	"net"
	"sync"
	"testing"
	"time"

	charonv1 "github.com/hidnira-lab/charon/core/gen/charonv1"
)

// recordingBackend is a TunnelBackend that only remembers how it was started.
type recordingBackend struct {
	mu        sync.Mutex
	socksPort int
	config    []byte
}

func (r *recordingBackend) Name() string { return "recording" }
func (r *recordingBackend) Start(_ int, cfg []byte, socksPort int, _ SocketProtector) error {
	r.mu.Lock()
	defer r.mu.Unlock()
	r.socksPort, r.config = socksPort, cfg
	return nil
}
func (r *recordingBackend) Stop() error { return nil }
func (r *recordingBackend) ReadStats(string) (*TrafficBytes, error) {
	return &TrafficBytes{}, nil
}
func (r *recordingBackend) started() (int, []byte) {
	r.mu.Lock()
	defer r.mu.Unlock()
	return r.socksPort, r.config
}

// The SOCKS inbound that the verification goes through must not sit on a fixed port: another
// proxy app on the phone can hold it, and then Xray cannot start and Connect fails for a
// reason the user cannot see. The port is free when chosen, is the one in the Xray config,
// and is the one the verifier dials.
func TestSocksPortIsChosenFreeAndUsedEverywhere(t *testing.T) {
	// Another app holds the old fixed port.
	if hold, err := net.Listen("tcp", fmt.Sprintf("127.0.0.1:%d", defaultSocksPort)); err == nil {
		defer hold.Close()
	}

	be := &recordingBackend{}
	cb, err := NewCoreBridgeWithBackend(t.TempDir(), newFakeNativeHost(), be, "0.1.0", "25.10.15")
	if err != nil {
		t.Fatal(err)
	}
	defer cb.Stop()
	_, _ = cb.drv.SetConfig(sampleAndroidConfig())
	cb.OnTileTapped()

	var port int
	var cfg []byte
	for deadline := time.Now().Add(2 * time.Second); time.Now().Before(deadline); time.Sleep(15 * time.Millisecond) {
		if port, cfg = be.started(); port != 0 {
			break
		}
	}
	if port == 0 {
		t.Fatal("the backend was never started")
	}
	if port == defaultSocksPort {
		t.Errorf("SOCKS port is the fixed %d, want a free port chosen for this session", defaultSocksPort)
	}

	var root struct {
		Inbounds []struct {
			Tag  string `json:"tag"`
			Port int    `json:"port"`
		} `json:"inbounds"`
	}
	if err := json.Unmarshal(cfg, &root); err != nil {
		t.Fatal(err)
	}
	inConfig := 0
	for _, in := range root.Inbounds {
		if in.Tag == "socks-in" {
			inConfig = in.Port
		}
	}
	if inConfig != port {
		t.Errorf("socks-in port in the Xray config is %d, the backend was given %d", inConfig, port)
	}
	if got, want := cb.socksAddr(), fmt.Sprintf("127.0.0.1:%d", port); got != want {
		t.Errorf("the verifier dials %s, want %s", got, want)
	}
	// Connect is still writing its state to the data folder: end only when it is done, or the
	// folder cannot be removed ("directory is not empty").
	waitPhase(t, cb, charonv1.Phase_PHASE_UP)
}

func TestSocksAddrFallsBackToTheDefaultBeforeAnySession(t *testing.T) {
	if got, want := (&CoreBridge{}).socksAddr(), fmt.Sprintf("127.0.0.1:%d", defaultSocksPort); got != want {
		t.Errorf("socksAddr = %s, want %s", got, want)
	}
}
