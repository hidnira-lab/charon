package supervisor

import (
	"encoding/json"
	"fmt"
	"io"
	"net"
	"os"
	"path/filepath"
	"testing"
	"time"

	charonv1 "github.com/hidnira-lab/charon/core/gen/charonv1"
	"github.com/hidnira-lab/charon/core/logbuf"
	"github.com/hidnira-lab/charon/core/machine"
)

// TestHelperProcess acts as a fake xray.exe child process when invoked by tests.
func TestHelperProcess(t *testing.T) {
	if os.Getenv("CHARON_TEST_HELPER_XRAY") != "1" {
		return
	}
	mode := os.Getenv("CHARON_TEST_HELPER_MODE")
	switch mode {
	case "run_and_wait":
		fmt.Println("[Info] Xray started on 192.0.2.10")
		time.Sleep(10 * time.Second)
	case "dump_config":
		raw, _ := io.ReadAll(os.Stdin)
		_ = os.WriteFile(os.Getenv("CHARON_TEST_HELPER_OUT"), raw, 0o600)
		time.Sleep(10 * time.Second)
	case "crash_port_in_use":
		fmt.Fprintln(os.Stderr, "[Error] failed to listen: Only one usage of each socket address is normally permitted")
		os.Exit(1)
	case "crash_wintun":
		fmt.Fprintln(os.Stderr, "[Error] failed to create wintun adapter")
		os.Exit(1)
	}
	os.Exit(0)
}

func sampleCfg() *charonv1.Config {
	return &charonv1.Config{
		Version:        1,
		ChosenServerId: "SRV-01",
		Servers: []*charonv1.Server{
			{
				Id:       "SRV-01",
				Protocol: charonv1.Protocol_PROTOCOL_VLESS_REALITY,
				Address:  "192.0.2.10",
				Port:     443,
				Uuid:     "00000000-0000-0000-0000-000000000001",
				Reality: &charonv1.Reality{
					PublicKey:  "FIXTURE_KEY_ONE",
					ServerName: "example.com",
					ShortId:    "0102",
				},
			},
		},
		Settings: &charonv1.Settings{
			KillSwitch:        true,
			AutoReconnect:     true,
			AllowLocalNetwork: true,
		},
	}
}

func TestSupervisor_StartAndStop(t *testing.T) {
	t.Setenv("CHARON_TEST_HELPER_XRAY", "1")
	t.Setenv("CHARON_TEST_HELPER_MODE", "run_and_wait")

	exe, err := os.Executable()
	if err != nil {
		t.Fatal(err)
	}

	cfg := sampleCfg()
	coreRing := logbuf.New(charonv1.LogSource_LOG_SOURCE_CHARON_CORE)
	coreRing.UpdateConfigSecrets(cfg)

	events := make(chan machine.Event, 8)
	sup := New(Config{
		XrayPath:     exe,
		Args:         []string{"-test.run=TestHelperProcess"},
		StartupGrace: 40 * time.Millisecond,
		CoreLogs:     coreRing,
		OnEvent: func(ev machine.Event) {
			events <- ev
		},
	})

	if err := sup.Start(cfg.Servers[0], cfg); err != nil {
		t.Fatal(err)
	}

	select {
	case ev := <-events:
		if ev.Type != machine.XrayStarted {
			t.Fatalf("got %v, want XrayStarted", ev)
		}
	case <-time.After(2 * time.Second):
		t.Fatal("timed out waiting for XrayStarted")
	}

	if err := sup.Stop(); err != nil {
		t.Fatal(err)
	}

	select {
	case ev := <-events:
		if ev.Type != machine.XrayStopped {
			t.Fatalf("got %v, want XrayStopped", ev)
		}
	case <-time.After(2 * time.Second):
		t.Fatal("timed out waiting for XrayStopped")
	}
}

func TestSupervisor_UnexpectedExitClassifiesReason(t *testing.T) {
	t.Setenv("CHARON_TEST_HELPER_XRAY", "1")
	t.Setenv("CHARON_TEST_HELPER_MODE", "crash_port_in_use")

	exe, err := os.Executable()
	if err != nil {
		t.Fatal(err)
	}

	cfg := sampleCfg()
	events := make(chan machine.Event, 8)
	sup := New(Config{
		XrayPath:     exe,
		Args:         []string{"-test.run=TestHelperProcess"},
		StartupGrace: 500 * time.Millisecond,
		OnEvent: func(ev machine.Event) {
			events <- ev
		},
	})

	if err := sup.Start(cfg.Servers[0], cfg); err != nil {
		t.Fatal(err)
	}

	select {
	case ev := <-events:
		if ev.Type != machine.XrayExited || ev.Reason != charonv1.FailureReason_FAILURE_PORT_IN_USE {
			t.Fatalf("got %+v, want XrayExited(FAILURE_PORT_IN_USE)", ev)
		}
	case <-time.After(2 * time.Second):
		t.Fatal("timed out waiting for XrayExited")
	}
}

// The SOCKS inbound that the verification goes through must not sit on a fixed port: another
// proxy app (the v1 app, for one) can hold it, and then Xray cannot bind and the connect fails.
// The port is free when chosen, is the one in the config Xray gets, and is the one SocksAddr reports.
func TestSupervisor_SocksPortIsChosenFreeEachStart(t *testing.T) {
	t.Setenv("CHARON_TEST_HELPER_XRAY", "1")
	t.Setenv("CHARON_TEST_HELPER_MODE", "dump_config")
	out := filepath.Join(t.TempDir(), "config.json")
	t.Setenv("CHARON_TEST_HELPER_OUT", out)

	// Another app holds the old fixed port.
	if hold, err := net.Listen("tcp", "127.0.0.1:10808"); err == nil {
		defer hold.Close()
	}

	exe, err := os.Executable()
	if err != nil {
		t.Fatal(err)
	}
	cfg := sampleCfg()
	sup := New(Config{
		XrayPath:     exe,
		Args:         []string{"-test.run=TestHelperProcess"},
		StartupGrace: 40 * time.Millisecond,
		OnEvent:      func(machine.Event) {},
	})
	if got := sup.SocksAddr(); got != "127.0.0.1:10808" {
		t.Errorf("before any start SocksAddr = %s, want the default 127.0.0.1:10808", got)
	}
	if err := sup.Start(cfg.Servers[0], cfg); err != nil {
		t.Fatal(err)
	}
	defer sup.Stop()

	var raw []byte
	for deadline := time.Now().Add(3 * time.Second); time.Now().Before(deadline); time.Sleep(20 * time.Millisecond) {
		if raw, _ = os.ReadFile(out); len(raw) > 0 {
			break
		}
	}
	if len(raw) == 0 {
		t.Fatal("the fake Xray never got a config")
	}
	var root struct {
		Inbounds []struct {
			Tag  string `json:"tag"`
			Port int    `json:"port"`
		} `json:"inbounds"`
	}
	if err := json.Unmarshal(raw, &root); err != nil {
		t.Fatal(err)
	}
	inConfig := 0
	for _, in := range root.Inbounds {
		if in.Tag == "socks-in" {
			inConfig = in.Port
		}
	}
	if inConfig == 0 || inConfig == 10808 {
		t.Fatalf("socks-in port in the config = %d, want a free port that is not 10808", inConfig)
	}
	if got, want := sup.SocksAddr(), fmt.Sprintf("127.0.0.1:%d", inConfig); got != want {
		t.Errorf("SocksAddr = %s, want %s", got, want)
	}
}
