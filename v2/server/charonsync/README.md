# server/charonsync

Zero-knowledge encrypted vault sync server for Charon (`charonsync`).

## Layout

- `cmd/charonsync`: single-binary server and operator CLI (`init`, `serve`, `status`, `devices list|revoke`, `pair`, `revisions list|restore`).
- `server`: HTTP `/v1/*` handlers (`health`, `enroll`, `pairing`, `pair`, `vault/meta`, `vault`, `vault/revisions`, `devices/self`) with `ETag` / `If-Match` optimistic concurrency and per-IP + global pairing rate limits.
- `store`: atomic JSON metadata store (`state.db`) and atomic blob store (`blobs/rev-<n>.charonvault`) retaining the last 5 revisions.
- `tlscert`: the self signed TLS certificate that `init -host` makes, and the fingerprint that pairing links carry.
- `datalock`: the lock that lets one process own a data directory.

## Changing state while the server runs

The server reads `state.db` once when it starts and keeps the state in memory, so it never sees a change made to the files under it, and its next write could undo that change. It therefore holds a lock on the data directory while it runs, and the commands that change state (`init`, `pair`, `devices revoke`, `revisions restore`) refuse while it does. The order is: stop the server, run the command, start the server. The commands that only read (`status`, `devices list`, `revisions list`) work at any time.

## Verify

```powershell
go test -race ./...
```

## Licence

GPL 3.0, the same as the rest of Charon. See `../../LICENSE`.
