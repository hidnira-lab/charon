package updater

import (
	"context"
	"os"
	"path/filepath"
	"strings"
	"testing"

	charonv1 "github.com/hidnira-lab/charon/core/gen/charonv1"
)

// A real Install button press once used up the sequence number before the installer had
// started: the prompt was never shown, the release was "refused as a downgrade" ever after.
// The number is used up only when the version that runs is the new one.
func TestAppSequenceIsUsedUpOnlyWhenTheNewVersionRuns(t *testing.T) {
	r := newRig(t)
	r.tunnelUp = true
	r.ag.tick(context.Background(), t0) // check, then download: the app update is READY

	st, ipcErr := r.ag.ApplyUpdate(&charonv1.ApplyUpdate{Kind: app, When: charonv1.ApplyWhen_APPLY_NOW})
	if ipcErr != nil || st.GetStage() != charonv1.UpdateStage_UPDATE_APPLYING || st.GetStagedInstaller() == "" {
		t.Fatalf("Apply now: want APPLYING with the staged installer, got %v / %v", st.GetStage(), ipcErr)
	}
	seqFile := filepath.Join(r.dir, "staging", "sequence.txt")
	if _, err := os.Stat(seqFile); err == nil {
		t.Fatal("Apply used up the sequence number before any installer ran")
	}

	// The installer did not run (prompt refused): the service starts again with 0.1.0.
	again := func(version string) *Agent {
		cfg := r.ag.cfg
		cfg.CurrentAppVersion = version
		ag, err := New(cfg)
		if err != nil {
			t.Fatal(err)
		}
		return ag
	}
	old := again("0.1.0")
	if _, err := os.Stat(seqFile); err == nil {
		t.Fatal("a service that still runs 0.1.0 must not use the number up")
	}
	if cst, cErr := old.CheckUpdate(context.Background()); cErr != nil || cst.GetStage() != charonv1.UpdateStage_UPDATE_AVAILABLE {
		t.Fatalf("the same release must be offered again, got %v / %v", cst.GetStage(), cErr)
	}

	// The installer ran: the service starts as 0.2.0 and the number is used up.
	updated := again("0.2.0")
	raw, err := os.ReadFile(seqFile)
	if err != nil || strings.TrimSpace(string(raw)) != "2" {
		t.Fatalf("after the update runs, sequence.txt should hold 2, got %q (%v)", raw, err)
	}
	if _, err := os.Stat(filepath.Join(r.dir, "staging", pendingAppFile)); err == nil {
		t.Fatal("the pending record should be gone once it is used up")
	}

	// The daily check fetches the same manifest again: after the update that is "up to date",
	// not a refused downgrade (a real click test saw "downgrade refused" forever).
	if cst, cErr := updated.CheckUpdate(context.Background()); cErr != nil || cst.GetStage() != charonv1.UpdateStage_UPDATE_UP_TO_DATE {
		t.Fatalf("after the update the same release must read up to date, got %v / %v", cst.GetStage(), cErr)
	}
}

func TestAppSequenceQueuedApplyAlsoWaits(t *testing.T) {
	r := newRig(t)
	r.tunnelUp = true
	r.ag.tick(context.Background(), t0)
	r.ag.cfg.IsTunnelIdle = func() bool { return false }
	if _, err := r.ag.ApplyUpdate(&charonv1.ApplyUpdate{Kind: app, When: charonv1.ApplyWhen_APPLY_WHEN_DISCONNECTED}); err != nil {
		t.Fatal(err)
	}
	r.ag.OnTunnelIdle()
	if _, err := os.Stat(filepath.Join(r.dir, "staging", "sequence.txt")); err == nil {
		t.Fatal("a queued apply used up the sequence number before any installer ran")
	}
	if _, err := os.Stat(filepath.Join(r.dir, "staging", pendingAppFile)); err != nil {
		t.Fatalf("the queued apply should leave the pending record: %v", err)
	}
}
