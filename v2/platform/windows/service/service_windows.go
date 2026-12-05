//go:build windows

package service

import (
	"context"
	"fmt"
	"net"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"time"

	"github.com/hidnira-lab/charon/core/driver"
	charonv1 "github.com/hidnira-lab/charon/core/gen/charonv1"
	"github.com/hidnira-lab/charon/core/logbuf"
	"github.com/hidnira-lab/charon/core/machine"
	"github.com/hidnira-lab/charon/core/quota"
	"github.com/hidnira-lab/charon/core/xrayconfig"
	"github.com/hidnira-lab/charon/platform/windows/icmp"
	"github.com/hidnira-lab/charon/platform/windows/pipe"
	"github.com/hidnira-lab/charon/platform/windows/stats"
	"github.com/hidnira-lab/charon/platform/windows/store"
	"github.com/hidnira-lab/charon/platform/windows/supervisor"
	"github.com/hidnira-lab/charon/platform/windows/updater"
	"github.com/hidnira-lab/charon/core/verify"
	"github.com/hidnira-lab/charon/platform/windows/wfp"
	"golang.org/x/sys/windows/svc"
)

const (
	ServiceName = "charon-service"

	pbtAPMResumeSuspend   = 0x0007
	pbtAPMResumeAutomatic = 0x0012
)

// Options configures the Windows service runtime paths and adapters.
type Options struct {
	DataDir           string // defaults to %ProgramData%\Charon
	ProgramDir        string // defaults to %ProgramFiles%\Charon
	PipeName          string // defaults to \\.\pipe\charon
	InstallingUserSID string // optional override; read from <DataDir>\owner.sid if empty
	ServiceVersion    string
	XrayVersion       string
	SocksPort         uint16 // 0: a free port for each session (what a real run uses); a value pins it (tests)
	EgressURL         string
	WFPEngine         wfp.Engine
}

// Runtime owns the live service components.
type Runtime struct {
	opts       Options
	clock      *RealClock
	store      *store.Store
	gate       *wfp.Gate
	sup        *supervisor.Supervisor
	stats      *stats.Reader
	quotas     *quota.Tracker
	coreLogs   *logbuf.Ring
	accessLogs *logbuf.Ring
	pipeSrv    *pipe.Server
	drv        *driver.Driver
	upd        *updater.Agent
}

// sessionVerifier runs the check against the SOCKS inbound of the session that is being
// verified. The port is picked at each start of Xray, so it is read when the check runs.
type sessionVerifier struct {
	sup  *supervisor.Supervisor
	opts func() verify.Options
}

func (v *sessionVerifier) Verify(ctx context.Context, server *charonv1.Server, cfg *charonv1.Config) (string, uint32, charonv1.FailureReason) {
	o := v.opts()
	o.SocksAddr = v.sup.SocksAddr()
	return verify.New(o).Verify(ctx, server, cfg)
}

// serverToTry is the chosen server, else the first saved one, nil when none is saved.
func serverToTry(cfg *charonv1.Config) *charonv1.Server {
	for _, sv := range cfg.GetServers() {
		if sv.GetId() == cfg.GetChosenServerId() {
			return sv
		}
	}
	if all := cfg.GetServers(); len(all) > 0 {
		return all[0]
	}
	return nil
}

// NewRuntime constructs and wires the service Runtime from opts.
func NewRuntime(opts Options) (*Runtime, error) {
	if opts.DataDir == "" {
		pd := os.Getenv("ProgramData")
		if pd == "" {
			pd = `C:\ProgramData`
		}
		opts.DataDir = filepath.Join(pd, "Charon")
	}
	if opts.ProgramDir == "" {
		pf := os.Getenv("ProgramFiles")
		if pf == "" {
			pf = `C:\Program Files`
		}
		opts.ProgramDir = filepath.Join(pf, "Charon")
	}
	if opts.PipeName == "" {
		opts.PipeName = pipe.DefaultPipeName
	}
	if opts.EgressURL == "" {
		opts.EgressURL = "https://1.1.1.1/cdn-cgi/trace"
	}
	if opts.WFPEngine == nil {
		opts.WFPEngine = wfp.NewRealEngine()
	}

	st := store.New(opts.DataDir)
	cfg, err := st.LoadConfig()
	if err != nil {
		return nil, fmt.Errorf("load config: %w", err)
	}
	saved, err := st.LoadSaved()
	if err != nil {
		return nil, fmt.Errorf("load saved session: %w", err)
	}
	initialQuotas, err := st.LoadQuotas()
	if err != nil {
		return nil, fmt.Errorf("load quotas: %w", err)
	}

	xrayPath := filepath.Join(opts.ProgramDir, "xray.exe")
	// A core update changes xray.exe while the service lives and across restarts, so the
	// version is what the binary says. The compiled in one is only the fallback.
	if v := supervisor.XrayVersion(xrayPath); v != "" {
		opts.XrayVersion = v
	}
	gate := wfp.NewGate(opts.WFPEngine, xrayPath)
	gate.SetTUNLookup(xrayconfig.DefaultTUNName, wfp.LuidByName)
	reconcileErr := gate.ReconcileOnBoot(saved.Connected)

	clock := NewRealClock()
	coreLogs := logbuf.New(charonv1.LogSource_LOG_SOURCE_CHARON_CORE)
	if reconcileErr != nil {
		// Not fatal: without administrator rights (console test runs) WFP
		// cannot be opened. On a real install this line is the evidence.
		coreLogs.Append(charonv1.LogLevel_LOG_LEVEL_ERROR, "gate: removing stale filters at start failed: "+reconcileErr.Error(), clock.NowMs())
	}
	accessLogs := logbuf.New(charonv1.LogSource_LOG_SOURCE_XRAY_ACCESS)
	coreLogs.UpdateConfigSecrets(cfg)
	accessLogs.UpdateConfigSecrets(cfg)

	qTracker := quota.New(time.Local, initialQuotas)
	statsReader := stats.NewReader(xrayconfig.DefaultTUNName)

	rt := &Runtime{
		opts:       opts,
		clock:      clock,
		store:      st,
		gate:       gate,
		stats:      statsReader,
		quotas:     qTracker,
		coreLogs:   coreLogs,
		accessLogs: accessLogs,
	}

	sup := supervisor.New(supervisor.Config{
		XrayPath:   xrayPath,
		BuildOpts:  xrayconfig.Options{SocksPort: opts.SocksPort},
		CoreLogs:   coreLogs,
		AccessLogs: accessLogs,
		NowMs:      clock.NowMs,
		OnEvent: func(ev machine.Event) {
			if rt.drv != nil {
				rt.drv.HandleEvent(ev)
			}
		},
	})
	rt.sup = sup

	ver := &sessionVerifier{sup: sup, opts: func() verify.Options {
		return verify.Options{
			EgressURL: opts.EgressURL,
			// After check 1 fails: does the server answer ping? The gate's permit for the
			// server address covers ICMP too, so this also works while it is Armed.
			Ping: icmp.Answers,
			Log: func(msg string) {
				coreLogs.Append(charonv1.LogLevel_LOG_LEVEL_WARN, msg, clock.NowMs())
			},
		}
	}}

	pipeSrv := pipe.NewServer(pipe.Config{
		ServiceVersion: opts.ServiceVersion,
		XrayVersion:    opts.XrayVersion,
		CoreLogs:       coreLogs,
		AccessLogs:     accessLogs,
		NowMs:          clock.NowMs,
		// The pipe ACL is the first check. This is the second one: the
		// service asks Windows who the connected client is.
		VerifyConn: func(c net.Conn) error {
			return pipe.VerifyConn(c, rt.ownerSID())
		},
	})
	rt.pipeSrv = pipeSrv

	drv := driver.New(cfg, saved, driver.Deps{
		Gate:         gate,
		Tunnel:       sup,
		Verifier:     ver,
		Stats:        statsReader,
		Store:        st,
		Clock:        clock,
		Notifier:     pipeSrv,
		QuotaTracker: qTracker,
		Log: func(msg string) {
			coreLogs.Append(charonv1.LogLevel_LOG_LEVEL_ERROR, msg, clock.NowMs())
		},
	})
	pipeSrv.SetDriver(drv)
	rt.drv = drv

	upAgent, err := updater.New(updater.Config{
		DataDir: opts.DataDir,
		// The core that runs is the xray.exe of the program folder, so that is the one to swap.
		BinDir:             opts.ProgramDir,
		CurrentAppVersion:  opts.ServiceVersion,
		CurrentCoreVersion: opts.XrayVersion,
		CoreVersionOf:      supervisor.XrayVersion,
		OnCoreVersion:      pipeSrv.SetXrayVersion,
		// A new core is accepted only when it takes every saved config (xray run -test),
		// and, once swapped in, only when it passes the handshake against the chosen server.
		ValidateCoreOnConfigs: func(candidate string) error {
			cfg := drv.Config()
			err := supervisor.TestSavedConfigs(candidate, cfg, xrayconfig.Options{SocksPort: 10808}) // -test only reads the config, nothing binds
			if err == nil {
				coreLogs.Append(charonv1.LogLevel_LOG_LEVEL_INFO,
					fmt.Sprintf("update: the new core takes all %d saved configs", len(cfg.GetServers())), clock.NowMs())
			}
			return err
		},
		ProbeCoreHandshake: func(candidate string) error {
			cfg := drv.Config()
			sv := serverToTry(cfg)
			if sv == nil {
				coreLogs.Append(charonv1.LogLevel_LOG_LEVEL_INFO, "update: no saved server, so the handshake of the new core was not tried", clock.NowMs())
				return nil
			}
			ctx, cancel := context.WithTimeout(context.Background(), 20*time.Second)
			defer cancel()
			err := supervisor.ProbeHandshake(ctx, candidate, sv, cfg, verify.Options{
				EgressURL: opts.EgressURL,
				Log: func(msg string) {
					coreLogs.Append(charonv1.LogLevel_LOG_LEVEL_WARN, msg, clock.NowMs())
				},
			})
			if err != nil {
				coreLogs.Append(charonv1.LogLevel_LOG_LEVEL_WARN, "update: the new core failed the handshake, the old one is put back ("+err.Error()+")", clock.NowMs())
			} else {
				coreLogs.Append(charonv1.LogLevel_LOG_LEVEL_INFO, "update: the new core passed the handshake", clock.NowMs())
			}
			return err
		},
		ManifestBaseURL: updater.ManifestBaseURL(os.Getenv("CHARON_MANIFEST_BASE_URL")),
		IsTunnelIdle: func() bool {
			return drv.Status().GetPhase() == charonv1.Phase_PHASE_IDLE
		},
		IsTunnelUp: func() bool {
			return drv.Status().GetPhase() == charonv1.Phase_PHASE_UP
		},
		Settings:      func() *charonv1.Settings { return drv.Config().GetSettings() },
		OnUpdateState: pipeSrv.BroadcastUpdateState,
	})
	if err == nil {
		pipeSrv.SetUpdater(upAgent)
		rt.upd = upAgent
	}

	return rt, nil
}

// Boot runs the boot matrix (ServiceStarted) on the Driver.
func (r *Runtime) Boot() {
	r.drv.HandleEvent(machine.Event{Type: machine.ServiceStarted})
}

// Driver returns the underlying core Driver.
func (r *Runtime) Driver() *driver.Driver {
	return r.drv
}

// ownerSID returns the SID of the user allowed to use the pipe: the explicit
// option, else the installer's owner.sid file, else (console runs that are not
// LocalSystem) the user running the process.
func (r *Runtime) ownerSID() string {
	if sid := r.opts.InstallingUserSID; sid != "" {
		return sid
	}
	if raw, err := os.ReadFile(filepath.Join(r.opts.DataDir, "owner.sid")); err == nil {
		return strings.TrimSpace(string(raw))
	}
	if cur, err := pipe.CurrentProcessUserSID(); err == nil && cur != "S-1-5-18" {
		return cur
	}
	return ""
}

// latencyEvery is how often the latency of the active server is measured while Up.
const latencyEvery = 5 * time.Second

// measureServerLatency is the TCP connect time to the server, 0 when it failed. The service
// dials the server directly: its address is routed outside the tunnel, as in check 1 of the
// verification.
func measureServerLatency(ctx context.Context, srv *charonv1.Server) uint32 {
	endpoint := net.JoinHostPort(strings.TrimSpace(srv.GetAddress()), strconv.Itoa(int(srv.GetPort())))
	return verify.TCPLatency(ctx, nil, endpoint, 3*time.Second)
}

// Run starts the named pipe server, boot matrix, stats loop, and network
// watcher until ctx is cancelled.
func (r *Runtime) Run(ctx context.Context) error {
	ln, err := pipe.ListenNamedPipe(r.opts.PipeName, r.ownerSID())
	if err != nil {
		return err
	}
	defer ln.Close()

	r.coreLogs.Append(charonv1.LogLevel_LOG_LEVEL_INFO, "charon-service listening on "+r.opts.PipeName, r.clock.NowMs())
	r.Boot()
	fmt.Fprintf(os.Stderr, "charon-service: listening on %s\n", r.opts.PipeName)

	go func() { _ = r.pipeSrv.Serve(ln) }()
	go r.statsLoop(ctx)
	go r.drv.ProbeLatency(ctx, latencyEvery, measureServerLatency)
	go r.watchNetworkLoop(ctx)
	if r.upd != nil {
		go r.upd.Run(ctx)
	}

	<-ctx.Done()
	r.clock.StopAll()
	r.pipeSrv.Close()
	_ = ln.Close()
	_ = r.sup.Stop()
	return nil
}

func (r *Runtime) statsLoop(ctx context.Context) {
	tick := time.NewTicker(1 * time.Second)
	defer tick.Stop()
	for {
		select {
		case <-ctx.Done():
			return
		case <-tick.C:
			st := r.drv.Status()
			if st.GetPhase() != charonv1.Phase_PHASE_UP {
				r.stats.ResetBaseline()
				continue
			}
			activeID := st.GetActiveServerId()
			now := r.clock.NowMs()
			dIn, dOut, tp, err := r.stats.Sample(activeID, now)
			if err != nil {
				continue
			}
			if tp != nil {
				r.pipeSrv.BroadcastThroughput(tp)
			}
			if dIn == 0 && dOut == 0 {
				continue
			}
			cfg := r.drv.Config()
			for _, sv := range cfg.GetServers() {
				if sv.GetId() == activeID {
					q := r.quotas.AddDelta(sv, dIn, dOut, now)
					if q != nil {
						_ = r.store.SaveQuotas(r.quotas.Snapshot())
						r.pipeSrv.NotifyQuota(q)
						r.drv.HandleEvent(machine.Event{
							Type:         machine.QuotaUpdated,
							ServerID:     activeID,
							CountedBytes: q.GetCountedBytes(),
						})
					}
					break
				}
			}
		}
	}
}

func (r *Runtime) watchNetworkLoop(ctx context.Context) {
	tick := time.NewTicker(2 * time.Second)
	defer tick.Stop()
	var prevSig, lastGateErr string
	for {
		select {
		case <-ctx.Done():
			return
		case <-tick.C:
			st := r.drv.Status()
			if st.GetPhase() != charonv1.Phase_PHASE_UP {
				prevSig = ""
				continue
			}
			tunPresent, sig := snapshotInterfaces(xrayconfig.DefaultTUNName)
			if !tunPresent {
				r.drv.HandleEvent(machine.Event{Type: machine.TunAdapterLost})
				prevSig = ""
				continue
			}
			// Xray creates the adapter after the Armed set went in. Let the gate
			// permit it, or the kill switch blocks all traffic routed into it.
			if err := r.gate.RefreshTUN(); err != nil && err.Error() != lastGateErr {
				lastGateErr = err.Error()
				r.coreLogs.Append(charonv1.LogLevel_LOG_LEVEL_ERROR, "gate: permitting the TUN adapter failed: "+lastGateErr, r.clock.NowMs())
			}
			if prevSig != "" && sig != prevSig {
				r.drv.HandleEvent(machine.Event{Type: machine.NetworkChanged})
			}
			prevSig = sig
		}
	}
}

func snapshotInterfaces(tunName string) (tunPresent bool, sig string) {
	ifcs, err := net.Interfaces()
	if err != nil {
		return true, ""
	}
	var b strings.Builder
	for _, ifc := range ifcs {
		if strings.EqualFold(ifc.Name, tunName) {
			if ifc.Flags&net.FlagUp != 0 {
				tunPresent = true
			}
			continue
		}
		if ifc.Flags&net.FlagUp == 0 || ifc.Flags&net.FlagLoopback != 0 {
			continue
		}
		addrs, _ := ifc.Addrs()
		b.WriteString(ifc.Name)
		for _, a := range addrs {
			b.WriteByte(':')
			b.WriteString(a.String())
		}
		b.WriteByte(';')
	}
	return tunPresent, b.String()
}

// Handler implements golang.org/x/sys/windows/svc.Handler for the Windows
// Service Control Manager.
type Handler struct {
	Runtime *Runtime
}

func (h *Handler) Execute(_ []string, reqs <-chan svc.ChangeRequest, changes chan<- svc.Status) (bool, uint32) {
	const accepted = svc.AcceptStop | svc.AcceptShutdown | svc.AcceptPowerEvent
	changes <- svc.Status{State: svc.StartPending}

	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()

	errCh := make(chan error, 1)
	go func() {
		errCh <- h.Runtime.Run(ctx)
	}()

	changes <- svc.Status{State: svc.Running, Accepts: accepted}

	for {
		select {
		case err := <-errCh:
			if err != nil {
				return false, 1
			}
			return false, 0
		case c := <-reqs:
			switch c.Cmd {
			case svc.Interrogate:
				changes <- c.CurrentStatus
			case svc.Stop, svc.Shutdown:
				changes <- svc.Status{State: svc.StopPending}
				cancel()
				<-errCh
				return false, 0
			case svc.PowerEvent:
				if c.EventType == pbtAPMResumeAutomatic || c.EventType == pbtAPMResumeSuspend {
					h.Runtime.Driver().HandleEvent(machine.Event{Type: machine.SystemResumed})
				}
			}
		}
	}
}
