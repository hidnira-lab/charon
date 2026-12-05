import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:charon/gen/charon/v1/charon.pb.dart';
import 'package:charon/state/pairing.dart';
import 'package:charon/sync/cert_pin.dart';
import 'package:charon/sync/sync_client.dart';
import 'package:charon/sync/sync_session.dart';
import 'package:charon/sync/token_store.dart';
import 'package:charon/sync/vault_codec.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';

const pinA = 'aabbccddeeff00112233445566778899aabbccddeeff00112233445566778899';
const secret = 'charon-boot-0123456789abcdef0123456789abcdef0123456789abcdef';

SyncController controller({TokenStore? tokens, SyncSessionStore? store}) => SyncController(
      tokenStore: tokens ?? MemoryTokenStore(),
      sessionStore: store,
      kdfMemoryKiB: VaultCodec.floorMemoryKiB,
      kdfIterations: VaultCodec.floorIterations,
      kdfParallelism: VaultCodec.floorParallelism,
      useIsolateForCrypto: false,
    );

void main() {
  group('the pin as typed or read from a link', () {
    test('64 hex characters are a pin, in any case; anything else is not', () {
      expect(normalizePin(pinA), pinA);
      expect(normalizePin(pinA.toUpperCase()), pinA);
      expect(normalizePin(' $pinA '), pinA);
      expect(normalizePin(pinA.substring(1)), isNull);
      expect(normalizePin('${pinA}0'), isNull);
      expect(normalizePin('z${pinA.substring(1)}'), isNull);
      expect(normalizePin(''), isNull);
      expect(normalizePin(null), isNull);
    });

    test('the fingerprint of bytes is their SHA-256 in lowercase hex', () {
      // SHA-256 of the three bytes "abc".
      expect(certFingerprint(utf8.encode('abc')), 'ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad');
    });
  });

  group('the pairing link', () {
    test('a link with a code and a pin gives the server, the code and the pin', () {
      final i = readPairInput(code: 'charon://pair?h=198.51.100.7%3A8443&t=K7QM4XPD&fp=$pinA', address: '');
      expect(i.ok, isTrue);
      expect(i.serverUrl, 'https://198.51.100.7:8443');
      expect(i.code, 'K7QM4XPD');
      expect(i.pin, pinA);
      expect(i.bootstrapSecret, isNull);
    });

    test('a link from `charonsync init` carries the secret of the first device', () {
      final i = readPairInput(code: 'charon://pair?h=198.51.100.7%3A8443&t=$secret&fp=$pinA', address: '');
      expect(i.ok, isTrue);
      expect(i.bootstrapSecret, secret);
      expect(i.code, isNull);
      expect(i.pin, pinA);
    });

    test('a link without a pin is still read: the system then decides whom to trust', () {
      final i = readPairInput(code: 'charon://pair?h=sync.example.com&t=K7QM4XPD', address: '');
      expect(i.ok, isTrue);
      expect(i.pin, isNull);
    });

    test('a link with a pin that is not a pin is refused, never read as no pin', () {
      final i = readPairInput(code: 'charon://pair?h=198.51.100.7&t=K7QM4XPD&fp=1234', address: '');
      expect(i.ok, isFalse);
    });

    test('a typed code has no pin', () {
      final i = readPairInput(code: 'K7QM 4XPD', address: '198.51.100.7:8443');
      expect(i.ok, isTrue);
      expect(i.pin, isNull);
    });

    test('the link Copy link makes carries the pin of this server', () {
      final link = pairingLink('https://198.51.100.7:8443', 'K7QM4XPD', pin: pinA);
      final i = readPairInput(code: link, address: '');
      expect(i.ok, isTrue);
      expect(i.serverUrl, 'https://198.51.100.7:8443');
      expect(i.code, 'K7QM4XPD');
      expect(i.pin, pinA);
      expect(pairingLink('https://198.51.100.7:8443', 'K7QM4XPD'), isNot(contains('fp=')));
    });
  });

  group('the pin in the saved session', () {
    test('it is saved and read back, and a bad one is dropped', () {
      final s = SyncSession(serverUrl: 'https://h:8443', deviceName: 'D', lastSeenRevision: 1, pin: pinA);
      expect(SyncSession.fromJson(s.toJson())?.pin, pinA);
      final bad = Map<String, Object?>.from(s.toJson())..['pin'] = 'not a pin';
      expect(SyncSession.fromJson(bad)?.pin, isNull);
      const none = SyncSession(serverUrl: 'https://h:8443', deviceName: 'D', lastSeenRevision: 1);
      expect(none.toJson().containsKey('pin'), isFalse);
    });
  });

  group('a real charonsync over TLS with its own certificate', () {
    late Directory tempDir;
    late String exe;
    final procs = <Process>[];

    setUpAll(() async {
      tempDir = await Directory.systemTemp.createTemp('charon_sync_pin_');
      exe = '${tempDir.path}${Platform.pathSeparator}charonsync_test.exe';
      final r = await Process.run('go', ['build', '-o', exe, './cmd/charonsync'], workingDirectory: '..${Platform.pathSeparator}server${Platform.pathSeparator}charonsync');
      if (r.exitCode != 0) fail('Failed to build charonsync:\n${r.stdout}\n${r.stderr}');
    });
    tearDown(() {
      for (final p in procs) {
        p.kill();
      }
      procs.clear();
    });
    tearDownAll(() async {
      try {
        await tempDir.delete(recursive: true);
      } catch (_) {}
    });

    Future<int> freePort() async {
      final s = await ServerSocket.bind(InternetAddress.loopbackIPv4, 0);
      final p = s.port;
      await s.close();
      return p;
    }

    /// `init -host`, then `serve` with no -cert: the files of init must be found.
    Future<({Map<String, String> init, String url})> startServer(String name, int port) async {
      final dir = await Directory('${tempDir.path}${Platform.pathSeparator}$name').create();
      final init = await Process.run(exe, ['init', '-data-dir', dir.path, '-host', '127.0.0.1:$port']);
      expect(init.exitCode, 0, reason: '${init.stderr}');
      final values = <String, String>{};
      for (final line in LineSplitter.split(init.stdout as String)) {
        final i = line.indexOf('=');
        if (i > 0) values[line.substring(0, i)] = line.substring(i + 1);
      }
      final proc = await Process.start(exe, ['serve', '-data-dir', dir.path, '-listen', '127.0.0.1:$port']);
      procs.add(proc);
      final ready = Completer<void>();
      proc.stderr.transform(utf8.decoder).transform(const LineSplitter()).listen((l) {
        if (l.contains('listening on') && !ready.isCompleted) ready.complete();
      });
      await ready.future.timeout(const Duration(seconds: 5));
      return (init: values, url: 'https://127.0.0.1:$port');
    }

    test('init prints the link of the first device, with the pin of the certificate that serve uses', () async {
      final port = await freePort();
      final s = await startServer('link', port);
      final fp = s.init['CERT_SHA256']!;
      expect(normalizePin(fp), fp);
      final i = readPairInput(code: s.init['FIRST_DEVICE_LINK']!, address: '');
      expect(i.ok, isTrue, reason: s.init['FIRST_DEVICE_LINK']);
      expect(i.serverUrl, s.url);
      expect(i.pin, fp);
      expect(i.bootstrapSecret, s.init['CHARONSYNC_BOOTSTRAP_SECRET']);
      // The server really presents that certificate.
      final c = await SecureSocket.connect('127.0.0.1', port, onBadCertificate: (_) => true);
      expect(certFingerprint(c.peerCertificate!.der), fp);
      c.destroy();
    }, timeout: const Timeout(Duration(minutes: 2)));

    test('the right pin enrols and survives a restart; a wrong pin or no pin is refused without using the secret', () async {
      final port = await freePort();
      final s = await startServer('main', port);
      final fp = s.init['CERT_SHA256']!;
      final boot = s.init['CHARONSYNC_BOOTSTRAP_SECRET']!;
      final wrong = '00${fp.substring(2)}';

      final bad = controller();
      expect(await bad.enrollFirstDevice(serverUrl: s.url, bootstrapSecret: boot, deviceName: 'Laptop', pin: wrong), isFalse);
      expect(bad.errorReason, SyncErrorReason.certificateInvalid);

      final none = controller();
      expect(await none.enrollFirstDevice(serverUrl: s.url, bootstrapSecret: boot, deviceName: 'Laptop'), isFalse);
      expect(none.errorReason, SyncErrorReason.certificateInvalid, reason: 'a self signed certificate is not trusted without a pin');

      final tokens = MemoryTokenStore();
      final store = FileSyncSessionStore('${tempDir.path}${Platform.pathSeparator}main_sync.json');
      final first = controller(tokens: tokens, store: store);
      expect(await first.enrollFirstDevice(serverUrl: s.url, bootstrapSecret: boot, deviceName: 'Laptop', pin: fp), isTrue, reason: 'the refused tries must not have used the secret');
      expect(await first.push(passphrase: 'correct-horse-battery-staple', localConfig: Config(), themeMode: ThemeMode.dark, locale: null), isTrue);

      final second = controller(tokens: tokens, store: store);
      expect(await second.restore(), isTrue);
      expect(second.pin, fp);
      expect((await second.readVaultMeta())?.revision, first.lastSeenRevision);
    }, timeout: const Timeout(Duration(minutes: 2)));

    test('a second device pairs with the link of the first, pin included', () async {
      final port = await freePort();
      final s = await startServer('pair', port);
      final a = controller();
      final fp = s.init['CERT_SHA256']!;
      expect(await a.enrollFirstDevice(serverUrl: s.url, bootstrapSecret: s.init['CHARONSYNC_BOOTSTRAP_SECRET']!, deviceName: 'Laptop', pin: fp), isTrue);
      final ticket = await a.issuePairingCode();
      expect(ticket, isNotNull);
      final link = pairingLink(a.serverUrl, ticket!.rawCode, pin: a.pin);
      final input = readPairInput(code: link, address: '');
      expect(input.ok, isTrue);
      final b = controller();
      expect(await b.pairWithCode(serverUrl: input.serverUrl!, code: input.code!, deviceName: 'Phone', pin: input.pin), isTrue);
      expect(b.pin, fp);
    }, timeout: const Timeout(Duration(minutes: 2)));

    test('a server that shows another certificate is refused, even on the same address', () async {
      final port = await freePort();
      final s = await startServer('old', port);
      final fp = s.init['CERT_SHA256']!;
      final tokens = MemoryTokenStore();
      final store = MemorySyncSessionStore();
      final first = controller(tokens: tokens, store: store);
      expect(await first.enrollFirstDevice(serverUrl: s.url, bootstrapSecret: s.init['CHARONSYNC_BOOTSTRAP_SECRET']!, deviceName: 'Laptop', pin: fp), isTrue);

      // Something else answers on that address, with a certificate of its own.
      for (final p in procs) {
        p.kill();
      }
      procs.clear();
      await Future<void>.delayed(const Duration(milliseconds: 300));
      final imposter = await startServer('imposter', port);
      expect(imposter.init['CERT_SHA256'], isNot(fp));

      final second = controller(tokens: tokens, store: store);
      expect(await second.restore(), isTrue);
      expect(await second.readVaultMeta(), isNull);
      expect(second.errorReason, SyncErrorReason.certificateInvalid);
    }, timeout: const Timeout(Duration(minutes: 2)));
  });
}
