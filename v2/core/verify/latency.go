package verify

import (
	"context"
	"net"
	"time"
)

// TCPLatency is how long a TCP connect to endpoint takes, in milliseconds, or 0 when it
// failed or took longer than timeout. A connect that worked is never 0, however fast it was.
//
// This is the number Home shows as latency. The verification of a new connection also takes a
// time, but that one holds the handshake of the tunnel and an HTTPS fetch, so it is seconds on
// a slow link and says little about the link. dial is the dialer of DialServer in [Options]:
// nil is a normal dial, and Android passes one whose sockets are kept out of the tunnel.
func TCPLatency(ctx context.Context, dial func(ctx context.Context, network, addr string) (net.Conn, error), endpoint string, timeout time.Duration) uint32 {
	if dial == nil {
		dial = (&net.Dialer{}).DialContext
	}
	ctx, cancel := context.WithTimeout(ctx, timeout)
	defer cancel()
	t0 := time.Now()
	conn, err := dial(ctx, "tcp", endpoint)
	if err != nil {
		return 0
	}
	ms := uint32(time.Since(t0).Milliseconds())
	_ = conn.Close()
	return max(ms, 1)
}
