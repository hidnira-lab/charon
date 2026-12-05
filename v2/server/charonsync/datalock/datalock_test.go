package datalock

import (
	"errors"
	"testing"
)

func TestHoldIsExclusiveUntilReleased(t *testing.T) {
	dir := t.TempDir()
	release, err := Hold(dir)
	if err != nil {
		t.Fatalf("first hold: %v", err)
	}
	if _, err := Hold(dir); !errors.Is(err, ErrBusy) {
		t.Fatalf("second hold while held = %v, want ErrBusy", err)
	}
	release()
	again, err := Hold(dir)
	if err != nil {
		t.Fatalf("hold after release: %v", err)
	}
	again()
}

func TestHoldCreatesTheDirectory(t *testing.T) {
	dir := t.TempDir() + "/not/there/yet"
	release, err := Hold(dir)
	if err != nil {
		t.Fatalf("hold in a new directory: %v", err)
	}
	release()
}

func TestDifferentDirectoriesDoNotBlockEachOther(t *testing.T) {
	a, err := Hold(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	defer a()
	b, err := Hold(t.TempDir())
	if err != nil {
		t.Fatalf("another directory must be free: %v", err)
	}
	b()
}
