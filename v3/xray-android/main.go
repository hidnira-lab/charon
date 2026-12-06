// Package main builds libxray.so: the official Xray core with a tiny C API, so
// the Rust core can run it in the same Android process. This is the only Go in
// Charon v3; Xray itself is Go, so the glue has to be Go too.
//
// Build: see build.ps1 (go build -buildmode=c-shared).
package main

/*
#include <stdint.h>
#include <stdlib.h>
typedef int (*charon_protect_fn)(int fd);
static int charon_call_protect(charon_protect_fn f, int fd) { return f(fd); }
*/
import "C"

import (
	"errors"
	"os"
	"strconv"
	"sync"
	"sync/atomic"
	"syscall"
	"unsafe"

	xcore "github.com/xtls/xray-core/core"
	"github.com/xtls/xray-core/features/stats"
	"github.com/xtls/xray-core/transport/internet"

	// Only what the config builder produces (same list as v2, keeps the library small).
	_ "github.com/xtls/xray-core/app/dispatcher"
	_ "github.com/xtls/xray-core/app/dns"
	_ "github.com/xtls/xray-core/app/log"
	_ "github.com/xtls/xray-core/app/policy"
	_ "github.com/xtls/xray-core/app/proxyman/inbound"
	_ "github.com/xtls/xray-core/app/proxyman/outbound"
	_ "github.com/xtls/xray-core/app/router"
	_ "github.com/xtls/xray-core/app/stats"
	_ "github.com/xtls/xray-core/main/json"
	_ "github.com/xtls/xray-core/proxy/blackhole"
	_ "github.com/xtls/xray-core/proxy/dns"
	_ "github.com/xtls/xray-core/proxy/freedom"
	_ "github.com/xtls/xray-core/proxy/socks"
	_ "github.com/xtls/xray-core/proxy/tun"
	_ "github.com/xtls/xray-core/proxy/vless/outbound"
	_ "github.com/xtls/xray-core/transport/internet/reality"
	_ "github.com/xtls/xray-core/transport/internet/tcp"
	_ "github.com/xtls/xray-core/transport/internet/tls"
	_ "github.com/xtls/xray-core/transport/internet/udp"
)

var (
	mu      sync.Mutex
	running *xcore.Instance
	// The protect callback of the current session. Xray keeps dialer controllers
	// forever, so one controller is registered and reads this.
	protect  atomic.Pointer[C.charon_protect_fn]
	ctrlOnce sync.Once
	ctrlErr  error
)

func cerr(err error) *C.char {
	if err == nil {
		return nil
	}
	return C.CString(err.Error())
}

func registerController() error {
	ctrlOnce.Do(func() {
		ctrlErr = internet.RegisterDialerController(func(_, _ string, c syscall.RawConn) error {
			p := protect.Load()
			if p == nil {
				return errors.New("no socket protector")
			}
			ok := false
			if err := c.Control(func(fd uintptr) { ok = C.charon_call_protect(*p, C.int(fd)) != 0 }); err != nil {
				return err
			}
			if !ok {
				return errors.New("VpnService.protect refused the socket")
			}
			return nil
		})
	})
	return ctrlErr
}

// CharonXrayStart starts Xray with the given JSON config, reading packets from
// tunFd. Every outgoing socket goes through protectFn first. Returns NULL on
// success, otherwise an error string the caller frees with CharonFree.
//
//export CharonXrayStart
func CharonXrayStart(config *C.char, length C.int, tunFd C.int, protectFn C.charon_protect_fn) *C.char {
	mu.Lock()
	defer mu.Unlock()
	if running != nil {
		return cerr(errors.New("xray already running"))
	}
	if err := registerController(); err != nil {
		return cerr(err)
	}
	fd := strconv.Itoa(int(tunFd))
	os.Setenv("XRAY_TUN_FD", fd)
	os.Setenv("xray.tun.fd", fd)
	protect.Store(&protectFn)

	inst, err := xcore.StartInstance("json", C.GoBytes(unsafe.Pointer(config), length))
	if err != nil {
		protect.Store(nil)
		return cerr(err)
	}
	running = inst
	return nil
}

// CharonXrayStop stops the running Xray. Returns NULL or an error string.
//
//export CharonXrayStop
func CharonXrayStop() *C.char {
	mu.Lock()
	defer mu.Unlock()
	if running == nil {
		return nil
	}
	err := running.Close()
	running = nil
	protect.Store(nil)
	os.Unsetenv("XRAY_TUN_FD")
	os.Unsetenv("xray.tun.fd")
	return cerr(err)
}

// CharonXrayTraffic writes the bytes sent and received through the outbound
// tagged "proxy". Returns 0 when Xray is not running.
//
//export CharonXrayTraffic
func CharonXrayTraffic(up, down *C.int64_t) C.int {
	mu.Lock()
	inst := running
	mu.Unlock()
	if inst == nil {
		return 0
	}
	m, _ := inst.GetFeature(stats.ManagerType()).(stats.Manager)
	if m == nil {
		return 0
	}
	if c := m.GetCounter("outbound>>>proxy>>>traffic>>>uplink"); c != nil {
		*up = C.int64_t(c.Value())
	}
	if c := m.GetCounter("outbound>>>proxy>>>traffic>>>downlink"); c != nil {
		*down = C.int64_t(c.Value())
	}
	return 1
}

// CharonFree frees a string returned by this library.
//
//export CharonFree
func CharonFree(p *C.char) { C.free(unsafe.Pointer(p)) }

func main() {}
