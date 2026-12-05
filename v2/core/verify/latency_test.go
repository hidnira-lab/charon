package verify

import (
	"context"
	"net"
	"testing"
	"time"
)

// The latency on Home is the time of a TCP connect to the server, measured again every few
// seconds. It is not the time of the verification request, which also holds the handshake of
// the tunnel and an HTTPS fetch and takes seconds on a slow link.

func TestTCPLatencyIsTheTimeOfAConnect(t *testing.T) {
	ln, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	defer ln.Close()
	go func() {
		for {
			c, err := ln.Accept()
			if err != nil {
				return
			}
			c.Close()
		}
	}()

	// A dial that takes 40 ms, as a server far away would.
	slow := func(ctx context.Context, network, addr string) (net.Conn, error) {
		time.Sleep(40 * time.Millisecond)
		return (&net.Dialer{}).DialContext(ctx, network, addr)
	}
	got := TCPLatency(context.Background(), slow, ln.Addr().String(), time.Second)
	if got < 40 || got > 400 {
		t.Fatalf("latency = %d ms, want about 40", got)
	}
}

func TestTCPLatencyIsAtLeastOneMillisecond(t *testing.T) {
	ln, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	defer ln.Close()
	go func() {
		for {
			c, err := ln.Accept()
			if err != nil {
				return
			}
			c.Close()
		}
	}()
	// A connect that is too fast to count is still a success: 0 means failure.
	if got := TCPLatency(context.Background(), nil, ln.Addr().String(), time.Second); got == 0 {
		t.Fatal("a connect that worked reported 0, which means failed")
	}
}

func TestTCPLatencyIsZeroWhenTheConnectFails(t *testing.T) {
	ln, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	addr := ln.Addr().String()
	ln.Close() // nothing listens there now: refused
	if got := TCPLatency(context.Background(), nil, addr, time.Second); got != 0 {
		t.Fatalf("a refused connect reported %d ms, want 0", got)
	}
}

func TestTCPLatencyGivesUpAtTheTimeout(t *testing.T) {
	silent := func(ctx context.Context, _, _ string) (net.Conn, error) {
		<-ctx.Done() // a server that never answers
		return nil, ctx.Err()
	}
	start := time.Now()
	got := TCPLatency(context.Background(), silent, "192.0.2.1:443", 150*time.Millisecond)
	if got != 0 {
		t.Errorf("a connect that timed out reported %d ms, want 0", got)
	}
	if time.Since(start) > 2*time.Second {
		t.Errorf("it waited %v for a 150 ms timeout", time.Since(start))
	}
}

func TestTCPLatencyStopsWhenTheCallerStops(t *testing.T) {
	silent := func(ctx context.Context, _, _ string) (net.Conn, error) {
		<-ctx.Done()
		return nil, ctx.Err()
	}
	ctx, cancel := context.WithCancel(context.Background())
	go func() { time.Sleep(50 * time.Millisecond); cancel() }()
	start := time.Now()
	TCPLatency(ctx, silent, "192.0.2.1:443", time.Minute)
	if time.Since(start) > 2*time.Second {
		t.Errorf("it kept going %v after the caller stopped", time.Since(start))
	}
}
