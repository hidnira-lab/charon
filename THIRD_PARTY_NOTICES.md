# Third party notices

Charon is licensed under GPL 3.0 (see `LICENSE`). It includes or ships the following third party software and assets, each under its own licence.

## Xray core

* Licence: Mozilla Public License 2.0
* Source: https://github.com/XTLS/Xray-core (release v26.3.27 for the v1 app, release 26.10.31 for the v2 service)
* Use: runs as a separate `xray` binary on Windows (placed by hand in a git ignored folder, not stored in this repository). On Android the v1 app stores a prebuilt `libxray.so` from the official release at `charon_vpn/android/app/src/main/jniLibs/arm64-v8a/`. It is unmodified.

## tproxy-config

* Licence: MIT
* Source: https://github.com/ssrlive/tproxy-config (version 7.0.7, authors listed in its `Cargo.toml`)
* Use: vendored in `vendor/tproxy-config-7.0.7/` with one local patch that starts its helper commands without opening a console window on Windows. The patch is marked in `src/lib.rs`.

## Protocol Buffers for Go

* Licence: BSD 3 Clause
* Source: https://github.com/protocolbuffers/protobuf-go (`google.golang.org/protobuf`, version v1.36.12)
* Use: runtime library of the Go module in `v2/core/`. The generated file `v2/core/gen/charonv1/charon.pb.go` is produced from `v2/proto/` with `protoc` and `protoc-gen-go`. Both are build tools and are not shipped.

## Go crypto

* Licence: BSD 3 Clause
* Source: https://pkg.go.dev/golang.org/x/crypto (`golang.org/x/crypto`, version v0.59.0)
* Use: `argon2` derives the key of `.charonvault` files in `v2/core/vault/` and the sync server. It pulls in `golang.org/x/sys` (BSD 3 Clause), which the sync server also uses directly for the lock on its data directory on Windows.

## Wintun

* Licence: the prebuilt `wintun.dll` is distributed under the Wintun "Prebuilt Binaries License" of WireGuard LLC, which allows redistributing it unmodified with an application. Check the licence text on https://www.wintun.net before each release.
* Source: https://www.wintun.net (version 0.14.1, Microsoft signed)
* Use: the layer 3 network adapter driver under the Windows tunnel. The installer places the official `wintun.dll` unmodified next to the service.

## go-winio

* Licence: MIT
* Source: https://github.com/microsoft/go-winio (version v0.6.4)
* Use: named pipe listener on Windows in `v2/core/cmd/fakecore/`. It will also serve the real service pipe in M2. It pulls in `golang.org/x/sys` (BSD 3 Clause).

## Dart packages of the v2 app

Used by `v2/app/`. Versions are pinned in `v2/app/pubspec.lock`.

| Package | Licence | Use |
|---|---|---|
| dart_ipc 2.0.2 (https://github.com/monkeyWie/dart_ipc) | MIT | Talks to the Charon service over a Windows named pipe, or a Unix socket |
| win32 6.4.0 | BSD 3 Clause | Windows API calls under dart_ipc and Windows Credential Manager token storage |
| ffi | BSD 3 Clause | Native memory helpers under dart_ipc and token storage |
| cryptography 2.9.0 (https://github.com/dint-dev/cryptography) | Apache 2.0 | Argon2id key derivation and AES 256 GCM encryption for `.charonvault` sync vaults |
| crypto 3.0.8 | BSD 3 Clause | Hash primitives under `cryptography` |
| protobuf 6.1.0 | BSD 3 Clause | Runtime for the generated message classes in `v2/app/lib/gen/` |
| fixnum 1.1.1 | BSD 3 Clause | 64 bit integers, which protobuf uses for uint64 fields |
| intl | BSD 3 Clause | Message formatting for the three languages |
| url_launcher 6.3.3 | BSD 3 Clause | Opens the guides and other links in the browser (https only) |

`protoc_plugin` (BSD 3 Clause) generates the Dart message classes and is a build tool that is not shipped. The Flutter SDK and its libraries are BSD 3 Clause.

## IP to Country Lite

* Licence: Creative Commons Attribution 4.0 (CC BY 4.0)
* Source: https://db-ip.com (IP to Country Lite database by DB-IP)
* Use: `v2/app/assets/geo/ipv4_country.bin.gz`, an offline IPv4 to country table that guesses the country of a server from its address. It is built with `v2/app/tool/build_geoip.dart`. The attribution is also shown on the Licences screen of the app.

## Fonts

All font families are licensed under the SIL Open Font License 1.1. Licence texts are next to the font files in `charon_vpn/assets/fonts/` (v1 app) and `v2/app/assets/fonts/` (v2 app).

| Font | Copyright | Licence text | Used by |
|---|---|---|---|
| Inter | 2016 The Inter Project Authors (https://github.com/rsms/inter) | `OFL-Inter.txt` | v1 and v2 app |
| Space Mono | 2016 Colophon Foundry (https://github.com/googlefonts/spacemono) | `OFL-SpaceMono.txt` | v2 app |
| JetBrains Mono | 2020 The JetBrains Mono Project Authors (https://github.com/JetBrains/JetBrainsMono) | `OFL-JetBrainsMono.txt` | v1 app |
| Rajdhani | 2014 Indian Type Foundry | `OFL-Rajdhani.txt` | v1 app |

## Other dependencies

Rust crates are listed in `Cargo.lock`, Dart packages in `charon_vpn/pubspec.lock` and Go modules in `v2/core/go.sum`. Each keeps its own licence. The Lucide icon set (ISC licence) is used through the `lucide_icons_flutter` package.

## Wintun

* Licence: GPL 2.0 (kernel driver, prebuilt and Microsoft signed by WireGuard LLC) and MIT (userspace headers and integration code)
* Source: https://www.wintun.net/ and https://git.zx2c4.com/wintun/ (version 0.14.1, copyright WireGuard LLC)
* Use: `wintun.dll` is not stored in this repository. On Windows it is placed next to `xray.exe` in the protected program folder (`%ProgramFiles%\Charon`) by the installer as an unmodified signed binary from the official Wintun release.
