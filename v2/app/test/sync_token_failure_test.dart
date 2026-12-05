import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:charon/l10n/generated/app_localizations.dart';
import 'package:charon/state/sync_view.dart';
import 'package:charon/sync/sync_client.dart';
import 'package:charon/sync/token_store.dart';
import 'package:charon/sync/vault_codec.dart';
import 'package:flutter/widgets.dart' show Locale;
import 'package:flutter_test/flutter_test.dart';

import 'support/fake_sync.dart';

/// A token store that cannot keep anything, like the Android one when its native side does not
/// answer. The server has already accepted the device by then, so the app must say that the
/// pairing was not kept, never stay on "checking the code".
class BrokenTokenStore implements TokenStore {
  @override
  Future<String?> readToken() async => null;
  @override
  Future<void> writeToken(String token) async => throw StateError('the secure storage does not answer');
  @override
  Future<void> deleteToken() async {}
}

SyncController controller(TokenStore tokens) => SyncController(
      tokenStore: tokens,
      kdfMemoryKiB: VaultCodec.floorMemoryKiB,
      kdfIterations: VaultCodec.floorIterations,
      kdfParallelism: VaultCodec.floorParallelism,
      useIsolateForCrypto: false,
    );

void main() {
  late Directory tempDir;
  late String exe;
  Process? proc;

  setUpAll(() async {
    tempDir = await Directory.systemTemp.createTemp('charon_sync_tokenfail_');
    exe = '${tempDir.path}${Platform.pathSeparator}charonsync_test.exe';
    final r = await Process.run('go', ['build', '-o', exe, './cmd/charonsync'], workingDirectory: '..${Platform.pathSeparator}server${Platform.pathSeparator}charonsync');
    if (r.exitCode != 0) fail('Failed to build charonsync:\n${r.stdout}\n${r.stderr}');
  });
  tearDown(() => proc?.kill());
  tearDownAll(() async {
    try {
      await tempDir.delete(recursive: true);
    } catch (_) {}
  });

  Future<({String url, String secret})> startServer() async {
    final dir = await Directory('${tempDir.path}${Platform.pathSeparator}data${DateTime.now().microsecondsSinceEpoch}').create();
    final init = await Process.run(exe, ['init', '-data-dir', dir.path]);
    final secret = (init.stdout as String).trim().replaceFirst('CHARONSYNC_BOOTSTRAP_SECRET=', '');
    final probe = await ServerSocket.bind(InternetAddress.loopbackIPv4, 0);
    final port = probe.port;
    await probe.close();
    proc = await Process.start(exe, ['serve', '-data-dir', dir.path, '-listen', '127.0.0.1:$port', '-behind-tls-proxy']);
    final ready = Completer<void>();
    proc!.stderr.transform(utf8.decoder).transform(const LineSplitter()).listen((l) {
      if (l.contains('listening on') && !ready.isCompleted) ready.complete();
    });
    await ready.future.timeout(const Duration(seconds: 5));
    return (url: 'http://127.0.0.1:$port', secret: secret);
  }

  test('enrolling when the token cannot be kept ends as an error, not busy, and is not paired', () async {
    final s = await startServer();
    final c = controller(BrokenTokenStore());
    final ok = await c.enrollFirstDevice(serverUrl: s.url, bootstrapSecret: s.secret, deviceName: 'Phone', allowLoopbackHttpForTests: true);
    expect(ok, isFalse);
    expect(c.state, SyncState.error);
    expect(c.errorReason, SyncErrorReason.storageFailed);
    expect(c.state, isNot(SyncState.paired));
  }, timeout: const Timeout(Duration(minutes: 2)));

  test('pairing with a code when the token cannot be kept ends the same way', () async {
    final s = await startServer();
    final first = controller(MemoryTokenStore());
    expect(await first.enrollFirstDevice(serverUrl: s.url, bootstrapSecret: s.secret, deviceName: 'Laptop', allowLoopbackHttpForTests: true), isTrue);
    final ticket = await first.issuePairingCode();
    expect(ticket, isNotNull);
    final second = controller(BrokenTokenStore());
    final ok = await second.pairWithCode(serverUrl: s.url, code: ticket!.rawCode, deviceName: 'Phone', allowLoopbackHttpForTests: true);
    expect(ok, isFalse);
    expect(second.state, SyncState.error);
    expect(second.errorReason, SyncErrorReason.storageFailed);
  }, timeout: const Timeout(Duration(minutes: 2)));

  test('the note says it plainly, in three languages, and asks for a new code', () async {
    final c = FakeSync(SyncState.error, fakeReason: SyncErrorReason.storageFailed);
    for (final (locale, text) in [
      ('en', "Couldn't save the pairing key on this device. Ask for a new pairing code and try again."),
      ('id', 'Kunci pasangan tidak bisa disimpan di perangkat ini. Minta kode pasangan baru lalu coba lagi.'),
      ('zh', '无法在这台设备上保存配对密钥。请重新获取配对码后再试。'),
    ]) {
      final l10n = await AppLocalizations.delegate.load(Locale(locale));
      expect(syncNote(l10n, c)?.text, text, reason: locale);
    }
  });
}
