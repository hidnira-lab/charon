import 'dart:async';
import 'dart:io';

import 'package:charon/sync/sync_client.dart';
import 'package:flutter_test/flutter_test.dart';

/// A sync server that takes the connection and then says nothing, like a path that drops
/// packets in the middle of a request. Without a limit the app waited for ever, with
/// "checking the code" on the screen and no way to know why.
void main() {
  late ServerSocket silent;
  final held = <Socket>[];

  setUp(() async {
    silent = await ServerSocket.bind(InternetAddress.loopbackIPv4, 0);
    silent.listen(held.add); // keeps the socket open and never answers
  });
  tearDown(() async {
    for (final s in held) {
      s.destroy();
    }
    held.clear();
    await silent.close();
  });

  test('a server that never answers ends as unreachable after the limit, not never', () async {
    final client = SyncServerClient(
      baseUrl: 'http://127.0.0.1:${silent.port}',
      allowLoopbackHttpForTests: true,
      requestTimeout: const Duration(milliseconds: 300),
    );
    final started = DateTime.now();
    await expectLater(
      client.getVaultMeta(token: 'device-token'),
      throwsA(isA<SyncServerException>().having((e) => e.reason, 'reason', SyncErrorReason.serverUnreachable)),
    );
    expect(DateTime.now().difference(started), lessThan(const Duration(seconds: 5)));
    client.close();
  }, timeout: const Timeout(Duration(seconds: 20)));

  test('the limit is generous by default, so a slow but live server is not cut off', () {
    final client = SyncServerClient(baseUrl: 'https://198.51.100.7:8443');
    expect(client.requestTimeout, greaterThanOrEqualTo(const Duration(seconds: 20)));
    client.close();
  });
}
