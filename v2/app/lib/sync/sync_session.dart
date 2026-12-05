import 'dart:convert';
import 'dart:io';

import 'cert_pin.dart';

/// What a paired device remembers about its sync server between launches: where the
/// server is, the name this device gave itself, and the highest vault revision it has
/// seen. The last one is what lets a rolled back server be noticed after a restart too.
///
/// The device token is NOT here. It stays in the operating system's secure storage
/// (`TokenStore`), so this file holds nothing that lets anybody talk to the server.
class SyncSession {
  const SyncSession({required this.serverUrl, required this.deviceName, required this.lastSeenRevision, this.pin});

  final String serverUrl;
  final String deviceName;
  final int lastSeenRevision;

  /// The fingerprint of the certificate this server must show, or null when the system
  /// decides whom to trust (a server with a name and an ordinary certificate).
  final String? pin;

  /// The format of the file, so a later version can read an older one.
  static const format = 1;

  Map<String, Object> toJson() => {
        'format': format,
        'serverUrl': serverUrl,
        'deviceName': deviceName,
        'lastSeenRevision': lastSeenRevision,
        'pin': ?pin,
      };

  /// Reads what [toJson] wrote. Null when there is no usable server address, since a
  /// session without one cannot be used. A bad name or revision falls back to a default.
  static SyncSession? fromJson(Object? json) {
    if (json is! Map) return null;
    final url = json['serverUrl'];
    if (url is! String || url.isEmpty || url.length > 300) return null;
    final name = json['deviceName'];
    final rev = json['lastSeenRevision'];
    return SyncSession(
      serverUrl: url,
      deviceName: name is String && name.length <= 80 ? name : '',
      lastSeenRevision: rev is int && rev >= 0 ? rev : 0,
      // A pin that is not a pin is dropped, which makes the certificate fail the system's
      // check: the safe side.
      pin: normalizePin(json['pin'] is String ? json['pin'] as String : null),
    );
  }
}

abstract interface class SyncSessionStore {
  /// Null when nothing usable is saved.
  Future<SyncSession?> load();
  Future<void> save(SyncSession session);
  Future<void> erase();
}

/// In memory, for tests.
class MemorySyncSessionStore implements SyncSessionStore {
  MemorySyncSessionStore([this._session]);
  SyncSession? _session;

  @override
  Future<SyncSession?> load() async => _session;

  @override
  Future<void> save(SyncSession session) async => _session = session;

  @override
  Future<void> erase() async => _session = null;
}

/// One small JSON file next to the one that remembers the looks (`ui.json`), so it lives in
/// the same per user folder on Windows and the same private folder on Android.
class FileSyncSessionStore implements SyncSessionStore {
  FileSyncSessionStore(this.path);

  /// `sync.json` in the folder that holds [uiPrefsPath].
  factory FileSyncSessionStore.besides(String uiPrefsPath) =>
      FileSyncSessionStore('${File(uiPrefsPath).parent.path}${Platform.pathSeparator}sync.json');

  final String path;

  @override
  Future<SyncSession?> load() async {
    try {
      final f = File(path);
      if (!await f.exists()) return null;
      // A file this big is not ours.
      if (await f.length() > 16 * 1024) return null;
      return SyncSession.fromJson(jsonDecode(await f.readAsString()));
    } catch (_) {
      return null;
    }
  }

  /// Writes to a side file and renames it over the real one, so a crash in the middle
  /// leaves the old file, never half of a new one.
  @override
  Future<void> save(SyncSession session) async {
    final target = File(path);
    final tmp = File('$path.tmp');
    try {
      await target.parent.create(recursive: true);
      await tmp.writeAsString(jsonEncode(session.toJson()), flush: true);
      await tmp.rename(path);
    } catch (_) {
      // Remembering is a convenience: a full disk or a locked file must not break a sync.
      try {
        if (await tmp.exists()) await tmp.delete();
      } catch (_) {}
    }
  }

  @override
  Future<void> erase() async {
    for (final p in [path, '$path.tmp']) {
      try {
        final f = File(p);
        if (await f.exists()) await f.delete();
      } catch (_) {}
    }
  }
}
