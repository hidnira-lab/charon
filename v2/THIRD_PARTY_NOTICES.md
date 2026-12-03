# Third-Party Notices

Charon is licensed under the GNU General Public License v3.0 (`LICENSE`). It ships with or depends on the following open source components.

## 1. Core Tunnel Engine

### Xray-core

* **License**: Mozilla Public License 2.0 (MPL 2.0)
* **Source**: https://github.com/XTLS/Xray-core (pinned release v26.10.31. Its TUN inbound writes the system routes and keeps the connections of Xray itself out of the tunnel)
* **Usage**: Bundled as a separate executable (`xray.exe`) on Windows and embedded in `charon.aar` on Android. Unmodified MPL 2.0 files remain under MPL 2.0; the combined distribution of Charon is conveyed under GPL 3.0 as permitted by MPL 2.0 Section 3.3.

## 2. Windows Network Adapter Driver

### Wintun (`wintun.dll` 0.14.1)

* **Copyright**: Copyright (C) 2018-2021 WireGuard LLC. All Rights Reserved.
* **License**: Prebuilt WHQL-signed binary distributed unmodified under WireGuard LLC's redistribution terms; driver source code is licensed under GPL 2.0.
* **Source**: https://www.wintun.net/

## 3. Go Standard Library and Modules

Versions below are the ones pinned in the `go.mod` files of `core`, `platform/windows`, `platform/android` and `server/charonsync`.

* **Go Standard Library**: BSD 3-Clause License (Copyright (c) 2009 The Go Authors)
* **`google.golang.org/protobuf` (v1.36.12)**: BSD 3-Clause License
* **`golang.org/x/crypto` (v0.59.0)**: BSD 3-Clause License
* **`golang.org/x/sys` (v0.50.0)**: BSD 3-Clause License
* **`github.com/Microsoft/go-winio` (v0.6.4)**: MIT License (Copyright (c) 2015 Microsoft). Used on Windows for the named pipe.
* **`golang.org/x/mobile` (bind runtime, in the Android AAR)**: BSD 3-Clause License (Copyright 2009 The Go Authors)

### Modules linked into the Android AAR through Xray-core

The Android build embeds Xray-core in `charon.aar`, so the Go modules that Xray-core needs are linked into the same library. This list comes from `go list -deps` for the Android build and is checked against the licence file of each module. Xray-core itself is described in section 1.

* **MPL 2.0**: `github.com/xtls/reality`, `layeh.com/gopher-luar`. Unmodified. Source is available from the upstream projects.
* **LGPL 3.0 with the static linking exception of the authors**: `github.com/juju/ratelimit` (v1.0.2). Unmodified. The exception allows conveying a combined work without the minimal corresponding source otherwise required by LGPL 3.0 section 4, provided the other terms are met. The licence text is in the module source.
* **Apache License 2.0**: `github.com/jackpal/go-nat-pmp` (v1.0.2), `github.com/klauspost/compress` (v1.20.0), `github.com/libp2p/go-nat` (v1.0.1), `github.com/pelletier/go-toml` (v1.9.5), `github.com/pires/go-proxyproto` (v0.16.0), `github.com/vishvananda/netlink` (v1.3.1), `github.com/vishvananda/netns` (v0.0.5), `google.golang.org/genproto/googleapis/rpc`, `google.golang.org/grpc` (v1.84.0), `gopkg.in/yaml.v2` (v2.4.0)
* **MIT License**: `github.com/andybalholm/brotli` (v1.2.3), `github.com/apernet/quic-go` (v0.61.1), `github.com/ghodss/yaml`, `github.com/klauspost/cpuid/v2` (v2.4.1), `github.com/koron/go-ssdp` (v0.0.4), `github.com/pion/dtls/v3` (v3.1.5), `github.com/pion/logging` (v0.2.4), `github.com/pion/stun/v3` (v3.1.7), `github.com/pion/transport/v4` (v4.1.0), `github.com/quic-go/qpack` (v0.6.0), `github.com/robfig/cron/v3` (v3.0.1), `github.com/yuin/gopher-lua` (v1.1.2), `golang.zx2c4.com/wireguard`, `lukechampine.com/blake3` (v1.4.1)
* **BSD 3-Clause License**: `github.com/google/gopacket` (v1.1.19), `github.com/google/uuid` (v1.6.0), `github.com/libp2p/go-netroute` (v0.2.1), `github.com/miekg/dns` (v1.1.73), `github.com/refraction-networking/utls`, `github.com/wlynxg/anet` (v0.0.5), `go4.org/netipx`, `golang.org/x/crypto/x509roots/fallback`, `golang.org/x/exp`, `golang.org/x/net` (v0.63.0), `golang.org/x/sync` (v0.25.0), `golang.org/x/text` (v0.44.0)
* **BSD 2-Clause License**: `github.com/gorilla/websocket` (v1.5.3), `github.com/huin/goupnp` (v1.2.0)

## 4. Flutter SDK and Dart Packages (`app`)

Versions below are the ones locked in `app/pubspec.lock`. Packages used only for development and testing (for example `flutter_lints` and `flutter_test`) are not shipped and are not listed. The iOS, macOS, Linux and web parts of the plugins below are not shipped either.

* **Flutter SDK**: BSD 3-Clause License (Copyright 2014 The Flutter Authors). The Flutter engine and its own third party components are listed with their licences in the Licences screen of the app.
* **`cryptography` (2.9.0)**: Apache License 2.0 (compatible with GPL 3.0)
* **`dart_ipc` (2.0.2)**: MIT License
* **`ffi` (2.2.0)**: BSD 3-Clause License
* **`file_selector` (1.1.0)**: BSD 3-Clause License (Copyright 2013 The Flutter Authors). Opens the system save and open dialogs for the vault file backup. Its platform packages `file_selector_windows` (0.9.3+6) and `file_selector_platform_interface` (2.7.0) have the same licence. `file_selector_android` (0.5.2+11) is under the Apache License 2.0.
* **`fixnum` (1.1.1)**: BSD 3-Clause License
* **`intl` (0.20.3)**: BSD 3-Clause License
* **`protobuf` (6.1.0)**: BSD 3-Clause License
* **`url_launcher` (6.3.3)**: BSD 3-Clause License (Copyright 2013 The Flutter Authors). Opens https links in the browser. Its platform packages `url_launcher_windows` (3.1.6), `url_launcher_android` (6.3.33) and `url_launcher_platform_interface` (2.3.2) have the same licence.
* **`win32` (6.4.0)**: BSD 3-Clause License
* **Packages pulled in by the ones above**, BSD 3-Clause License unless noted: `async` (2.13.1), `characters` (1.4.1), `collection` (1.19.1), `cross_file` (0.3.5+5), `crypto` (3.0.8), `ffi_leak_tracker` (0.1.2), `http` (1.6.0), `http_parser` (4.1.2), `meta` (1.18.3), `path` (1.9.1), `plugin_platform_interface` (2.1.8), `source_span` (1.10.2), `string_scanner` (1.4.1), `term_glyph` (1.2.2), `typed_data` (1.4.0), `vector_math` (2.4.0), `web` (1.1.2). Apache License 2.0: `clock` (1.1.3), `material_color_utilities` (0.13.0).

## 5. Fonts

### Inter

* **Author**: Rasmus Andersson
* **License**: SIL Open Font License 1.1
* **Source**: https://github.com/rsms/inter

### Space Mono

* **Author**: Colophon Foundry
* **License**: SIL Open Font License 1.1
* **Source**: https://github.com/googlefonts/spacemono

## 6. Data

### IP to Country Lite (DB-IP)

* **Provider**: DB-IP.com, https://db-ip.com
* **License**: Creative Commons Attribution 4.0 International (CC BY 4.0), https://creativecommons.org/licenses/by/4.0/
* **Attribution**: This product includes the IP to Country Lite database by DB-IP, available from https://db-ip.com.
* **Usage**: The IPv4 part of the November 2026 release is packed by `app/tool/build_geoip.dart` into `app/assets/geo/ipv4_country.bin.gz` (neighbouring ranges of one country merged, IPv6 left out). The Add server dialog uses it offline to suggest the country of a server given as an IP address. The address is never sent anywhere. The data is changed only by that packing. To refresh it, download a newer CSV from DB-IP and run the tool.

### GeoNames cities (GeoNames)

* **Provider**: GeoNames, https://www.geonames.org
* **License**: Creative Commons Attribution 4.0 International (CC BY 4.0), https://creativecommons.org/licenses/by/4.0/
* **Attribution**: This product includes the GeoNames geographical database, available from https://www.geonames.org.
* **Usage**: The `cities15000` dump (cities with 15,000 people or more, downloaded 14 November 2026 from https://download.geonames.org/export/dump/) is packed by `app/tool/build_cities.dart` into `app/assets/geo/cities.bin.gz`. Only the ASCII name, the position (rounded to 0.01 degree), the country and the population are kept. The Settings greeting uses it offline to turn the position the PC reports into a city name. The position is used once and is never stored or sent anywhere. The data is changed only by that packing. To refresh it, download a newer dump and run the tool.
