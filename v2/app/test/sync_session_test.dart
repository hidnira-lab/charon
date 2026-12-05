import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:charon/gen/charon/v1/charon.pb.dart';
import 'package:charon/state/home_controller.dart';
import 'package:charon/sync/sync_client.dart';
import 'package:charon/sync/sync_session.dart';
import 'package:charon/sync/token_store.dart';
import 'package:charon/sync/vault_codec.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';

SyncController controller({TokenStore? tokens, SyncSessionStore? store}) => SyncController(
      tokenStore: tokens ?? MemoryTokenStore(),
      sessionStore: store,
      kdfMemoryKiB: VaultCodec.floorMemoryKiB,
      kdfIterations: VaultCodec.floorIterations,
      kdfParallelism: VaultCodec.floorParallelism,
      useIsolateForCrypto: false,
    );

void main() {
  group('the file that remembers the sync session', () {
    late Directory dir;
    late String path;
    setUp(() async {
      dir = await Directory.systemTemp.createTemp('charon_sync_session_');
      path = '${dir.path}${Platform.pathSeparator}sync.json';
    });
    tearDown(() async {
      try {
        await dir.delete(recursive: true);
      } catch (_) {}
    });

    test('what was saved is read back', () async {
      final s = FileSyncSessionStore(path);
      await s.save(const SyncSession(serverUrl: 'https://198.51.100.7:8443', deviceName: 'Laptop', lastSeenRevision: 7));
      final back = await FileSyncSessionStore(path).load();
      expect(back?.serverUrl, 'https://198.51.100.7:8443');
      expect(back?.deviceName, 'Laptop');
      expect(back?.lastSeenRevision, 7);
    });

    test('no file, a broken file, a huge file and a file without an address all read as nothing', () async {
      final s = FileSyncSessionStore(path);
      expect(await s.load(), isNull);
      await File(path).writeAsString('{not json');
      expect(await s.load(), isNull);
      await File(path).writeAsString(jsonEncode({'format': 1, 'serverUrl': 5, 'deviceName': 'x', 'lastSeenRevision': 1}));
      expect(await s.load(), isNull);
      await File(path).writeAsString(' ' * (20 * 1024));
      expect(await s.load(), isNull);
    });

    test('a negative or wrong typed revision falls back to 0, not a crash', () async {
      await File(path).writeAsString(jsonEncode({'format': 1, 'serverUrl': 'https://h', 'deviceName': 'D', 'lastSeenRevision': -3}));
      expect((await FileSyncSessionStore(path).load())?.lastSeenRevision, 0);
      await File(path).writeAsString(jsonEncode({'format': 1, 'serverUrl': 'https://h', 'deviceName': 'D', 'lastSeenRevision': 'x'}));
      expect((await FileSyncSessionStore(path).load())?.lastSeenRevision, 0);
    });

    test('erase removes the file and its side file', () async {
      final s = FileSyncSessionStore(path);
      await s.save(const SyncSession(serverUrl: 'https://h', deviceName: 'D', lastSeenRevision: 1));
      await File('$path.tmp').writeAsString('left over');
      await s.erase();
      expect(File(path).existsSync(), isFalse);
      expect(File('$path.tmp').existsSync(), isFalse);
    });
  });

  group('SyncController.restore', () {
    test('a saved session with a token comes back paired, with the revision it had', () async {
      final tokens = MemoryTokenStore();
      await tokens.writeToken('device-token');
      final store = MemorySyncSessionStore(const SyncSession(serverUrl: 'https://198.51.100.7:8443', deviceName: 'Laptop', lastSeenRevision: 7));
      final c = controller(tokens: tokens, store: store);
      expect(c.state, SyncState.unpaired);
      expect(await c.restore(), isTrue);
      expect(c.state, SyncState.paired);
      expect(c.serverUrl, 'https://198.51.100.7:8443');
      expect(c.deviceName, 'Laptop');
      expect(c.lastSeenRevision, 7);
    });

    test('a session without a token is forgotten: nothing could sign the requests', () async {
      final store = MemorySyncSessionStore(const SyncSession(serverUrl: 'https://h:8443', deviceName: 'D', lastSeenRevision: 3));
      final c = controller(store: store);
      expect(await c.restore(), isFalse);
      expect(c.state, SyncState.unpaired);
      expect(await store.load(), isNull);
    });

    test('a token without a session stays unpaired: there is no server to talk to', () async {
      final tokens = MemoryTokenStore();
      await tokens.writeToken('device-token');
      final c = controller(tokens: tokens, store: MemorySyncSessionStore());
      expect(await c.restore(), isFalse);
      expect(c.state, SyncState.unpaired);
    });

    test('a saved address that is not https is refused, never used', () async {
      final tokens = MemoryTokenStore();
      await tokens.writeToken('device-token');
      final c = controller(tokens: tokens, store: MemorySyncSessionStore(const SyncSession(serverUrl: 'http://sync.example.com:8443', deviceName: 'D', lastSeenRevision: 1)));
      expect(await c.restore(), isFalse);
      expect(c.state, SyncState.unpaired);
    });

    test('without a store nothing is remembered and restore does nothing', () async {
      final tokens = MemoryTokenStore();
      await tokens.writeToken('device-token');
      expect(await controller(tokens: tokens).restore(), isFalse);
    });

    test('unpairing and forgetting wipe the saved session', () async {
      final tokens = MemoryTokenStore();
      await tokens.writeToken('device-token');
      final store = MemorySyncSessionStore(const SyncSession(serverUrl: 'https://198.51.100.7:8443', deviceName: 'Laptop', lastSeenRevision: 7));
      final c = controller(tokens: tokens, store: store);
      await c.restore();
      await c.forgetLocal();
      expect(c.state, SyncState.unpaired);
      expect(await store.load(), isNull);
      expect(await tokens.readToken(), isNull);
    });

    test('renaming the device is remembered once paired', () async {
      final tokens = MemoryTokenStore();
      await tokens.writeToken('device-token');
      final store = MemorySyncSessionStore(const SyncSession(serverUrl: 'https://198.51.100.7:8443', deviceName: 'Laptop', lastSeenRevision: 7));
      final c = controller(tokens: tokens, store: store);
      await c.restore();
      c.setDeviceName('Work PC');
      await Future<void>.delayed(Duration.zero);
      expect((await store.load())?.deviceName, 'Work PC');
    });
  });

  test('Erase all data forgets the pairing too, so a restart does not bring it back', () async {
    final tokens = MemoryTokenStore();
    await tokens.writeToken('device-token');
    final store = MemorySyncSessionStore(const SyncSession(serverUrl: 'https://198.51.100.7:8443', deviceName: 'Laptop', lastSeenRevision: 7));
    final home = HomeController(syncController: controller(tokens: tokens, store: store));
    await home.sync.restore();
    expect(home.sync.state, SyncState.paired);
    await home.eraseAllData();
    expect(home.sync.state, SyncState.unpaired);
    expect(await store.load(), isNull);
    expect(await tokens.readToken(), isNull);
    expect(await controller(tokens: tokens, store: store).restore(), isFalse);
  });

  group('after a restart, against a real charonsync', () {
    late Directory tempDir;
    late String serverExe;
    setUpAll(() async {
      tempDir = await Directory.systemTemp.createTemp('charon_sync_restart_');
      serverExe = '${tempDir.path}${Platform.pathSeparator}charonsync_test.exe';
      final r = await Process.run('go', ['build', '-o', serverExe, './cmd/charonsync'], workingDirectory: '..${Platform.pathSeparator}server${Platform.pathSeparator}charonsync');
      if (r.exitCode != 0) fail('Failed to build charonsync:\n${r.stdout}\n${r.stderr}');
    });
    tearDownAll(() async {
      try {
        await tempDir.delete(recursive: true);
      } catch (_) {}
    });

    test('the paired device is still paired, keeps its revision, and the server still knows its token', () async {
      final dataDir = await Directory('${tempDir.path}${Platform.pathSeparator}data').create();
      final init = await Process.run(serverExe, ['init', '-data-dir', dataDir.path]);
      expect(init.exitCode, 0, reason: '${init.stderr}');
      final secret = (init.stdout as String).trim().replaceFirst('CHARONSYNC_BOOTSTRAP_SECRET=', '');
      final probe = await ServerSocket.bind(InternetAddress.loopbackIPv4, 0);
      final port = probe.port;
      await probe.close();
      final proc = await Process.start(serverExe, ['serve', '-data-dir', dataDir.path, '-listen', '127.0.0.1:$port', '-behind-tls-proxy']);
      final ready = Completer<void>();
      proc.stderr.transform(utf8.decoder).transform(const LineSplitter()).listen((l) {
        if (l.contains('listening on') && !ready.isCompleted) ready.complete();
      });
      try {
        await ready.future.timeout(const Duration(seconds: 5));
        final url = 'http://127.0.0.1:$port';
        final tokens = MemoryTokenStore(); // the OS credential store survives a restart
        final store = FileSyncSessionStore('${tempDir.path}${Platform.pathSeparator}sync.json');

        final first = controller(tokens: tokens, store: store);
        expect(await first.enrollFirstDevice(serverUrl: url, bootstrapSecret: secret, deviceName: 'Laptop', allowLoopbackHttpForTests: true), isTrue);
        expect(await first.push(passphrase: 'correct-horse-battery-staple', localConfig: Config(), themeMode: ThemeMode.dark, locale: null), isTrue);
        final revision = first.lastSeenRevision;
        expect(revision, greaterThan(0));
        // The window is closed: a new controller knows only what is on disk and in the credential store.
        final second = controller(tokens: tokens, store: store);
        expect(second.state, SyncState.unpaired);
        expect(await second.restore(allowLoopbackHttpForTests: true), isTrue);
        expect(second.state, SyncState.paired);
        expect(second.serverUrl, url);
        expect(second.deviceName, 'Laptop');
        expect(second.lastSeenRevision, revision);
        final meta = await second.readVaultMeta();
        expect(meta, isNotNull, reason: 'the restored client must be able to talk to the server');
        expect(meta!.revision, revision);
      } finally {
        proc.kill();
      }
    }, timeout: const Timeout(Duration(minutes: 2)));
  });
}
