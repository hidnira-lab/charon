package service

import (
	"context"
	"net"
	"testing"

	charonv1 "github.com/hidnira-lab/charon/core/gen/charonv1"
)

// The latency on Home is a TCP connect to the active server, measured again every few seconds
// while Up. The service dials the server directly: its address is routed outside the tunnel.
func TestMeasureServerLatencyConnectsToTheServer(t *testing.T) {
	ln, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	go func() {
		for {
			c, err := ln.Accept()
			if err != nil {
				return
			}
			c.Close()
		}
	}()
	srv := &charonv1.Server{Id: "SRV-01", Address: "127.0.0.1", Port: uint32(ln.Addr().(*net.TCPAddr).Port)}

	if got := measureServerLatency(context.Background(), srv); got == 0 {
		t.Fatal("a server that accepts the connection measured 0, which means failed")
	}
	ln.Close()
	if got := measureServerLatency(context.Background(), srv); got != 0 {
		t.Fatalf("a server that refuses the connection measured %d ms, want 0", got)
	}
}
