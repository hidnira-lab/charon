// Package datalock lets one process at a time own a charonsync data directory.
//
// The server reads state.db once when it starts and keeps the state in memory. A command that
// changed the files under a running server would never be seen by it, and the server's next
// write could undo the change. So the server holds this lock while it runs, and the commands
// that change state take it for the moment they run: if the server has it, they refuse.
//
// The operating system lets go of the lock when the process ends, however it ends, so a crash
// leaves nothing behind to clean up.
package datalock

import (
	"errors"
	"os"
	"path/filepath"
)

// ErrBusy means another process holds the data directory.
var ErrBusy = errors.New("the data directory is in use by another charonsync")

const fileName = "charonsync.lock"

// Hold takes the exclusive lock on dir (created if it is not there) and returns the function
// that lets it go. It does not wait: when somebody else holds it, the error is ErrBusy.
func Hold(dir string) (release func(), err error) {
	if err := os.MkdirAll(dir, 0o700); err != nil {
		return nil, err
	}
	f, err := os.OpenFile(filepath.Join(dir, fileName), os.O_CREATE|os.O_RDWR, 0o600)
	if err != nil {
		return nil, err
	}
	if err := lock(f); err != nil {
		f.Close()
		return nil, err
	}
	return func() { f.Close() }, nil
}
