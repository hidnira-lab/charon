package main

import (
	"bufio"
	"bytes"
	"net"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"strings"
	"testing"
	"time"
)

// The server keeps the state in memory after it starts, so a command that changes the data
// files under a running server is never seen by it, and the server's next write can undo it.
// These tests run the real binary: while serve runs, the commands that change state refuse and
// say what to do, the ones that only read still work, and once serve is gone they work again.
func build(t *testing.T) string {
	t.Helper()
	exe := filepath.Join(t.TempDir(), "charonsync_test")
	if runtime.GOOS == "windows" {
		exe += ".exe"
	}
	if out, err := exec.Command("go", "build", "-o", exe, ".").CombinedOutput(); err != nil {
		t.Fatalf("build: %v\n%s", err, out)
	}
	return exe
}

func run(exe string, args ...string) (string, string, int) {
	cmd := exec.Command(exe, args...)
	var so, se bytes.Buffer
	cmd.Stdout, cmd.Stderr = &so, &se
	err := cmd.Run()
	code := 0
	if ee, ok := err.(*exec.ExitError); ok {
		code = ee.ExitCode()
	} else if err != nil {
		code = -1
	}
	return so.String(), se.String(), code
}

func startServe(t *testing.T, exe, dir string) *exec.Cmd {
	t.Helper()
	l, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	addr := l.Addr().String()
	l.Close()
	cmd := exec.Command(exe, "serve", "-data-dir", dir, "-listen", addr, "-behind-tls-proxy")
	stderr, _ := cmd.StderrPipe()
	if err := cmd.Start(); err != nil {
		t.Fatal(err)
	}
	ready := make(chan bool, 1)
	go func() {
		sc := bufio.NewScanner(stderr)
		for sc.Scan() {
			if strings.Contains(sc.Text(), "listening on") {
				ready <- true
				return
			}
		}
		ready <- false
	}()
	select {
	case ok := <-ready:
		if !ok {
			t.Fatal("serve ended before it was listening")
		}
	case <-time.After(10 * time.Second):
		t.Fatal("serve did not start")
	}
	return cmd
}

func TestCommandsThatChangeStateRefuseWhileServeRuns(t *testing.T) {
	exe := build(t)
	dir := filepath.Join(t.TempDir(), "data")
	if _, se, code := run(exe, "init", "-data-dir", dir); code != 0 {
		t.Fatalf("init: %d %s", code, se)
	}
	serve := startServe(t, exe, dir)
	killed := false
	defer func() {
		if !killed {
			serve.Process.Kill()
			serve.Wait()
		}
	}()

	for _, args := range [][]string{
		{"init", "-data-dir", dir},
		{"pair", "-data-dir", dir},
		{"devices", "revoke", "-data-dir", dir, "dev-none"},
		{"revisions", "restore", "-data-dir", dir, "1"},
	} {
		so, se, code := run(exe, args...)
		if code == 0 {
			t.Errorf("%v must refuse while serve runs, it printed %q", args, so)
		}
		if !strings.Contains(se, "serve") || !strings.Contains(se, "stop") {
			t.Errorf("%v must say to stop the server, got %q", args, se)
		}
		if strings.Contains(so, "PAIRING_CODE") || strings.Contains(so, "CHARONSYNC_BOOTSTRAP_SECRET") {
			t.Errorf("%v must not make a code or a secret the server will never see: %q", args, so)
		}
	}

	for _, args := range [][]string{
		{"status", "-data-dir", dir},
		{"devices", "list", "-data-dir", dir},
		{"revisions", "list", "-data-dir", dir},
	} {
		if _, se, code := run(exe, args...); code != 0 {
			t.Errorf("%v only reads, it must work while serve runs: %d %s", args, code, se)
		}
	}

	if _, se, code := run(exe, "serve", "-data-dir", dir, "-listen", "127.0.0.1:0", "-behind-tls-proxy"); code == 0 || !strings.Contains(se, "already") {
		t.Errorf("a second serve on the same data must refuse: %d %q", code, se)
	}

	serve.Process.Kill()
	serve.Wait()
	killed = true
	time.Sleep(200 * time.Millisecond)
	if so, se, code := run(exe, "pair", "-data-dir", dir); code != 0 || !strings.Contains(so, "PAIRING_CODE") {
		t.Errorf("pair must work once serve is gone: %d %q %q", code, so, se)
	}
	_ = os.Remove(dir)
}
