import 'dart:async';
import 'dart:io';
import 'dart:typed_data';

import 'package:charon/core/transport.dart';
import 'package:dart_ipc/dart_ipc.dart' as ipc;
import 'package:flutter_test/flutter_test.dart';

// The service can die while the window still sends frames. `Socket.add` writes later, so the
// failure (Win32 error 232 on a pipe) used to come back as an uncaught async error instead of
// the CoreClosedException that send promises. In a test it hung the test for 10 minutes.
void main() {
  test('writes to a pipe the service has closed end in CoreClosedException, no stray error', () async {
    final path = r'\\.\pipe\charon-it-closed-' '$pid-${DateTime.now().microsecondsSinceEpoch}';
    final stray = <Object>[];
    var reported = false;

    await runZonedGuarded(() async {
      final server = await ipc.bind(path);
      final accepted = Completer<Socket>();
      server.listen(accepted.complete);

      final transport = await IpcTransport.connect(path);
      (await accepted.future).destroy();

      for (var i = 0; i < 100 && !reported; i++) {
        try {
          transport.send(Uint8List(64));
        } on CoreClosedException {
          reported = true;
        }
        await Future<void>.delayed(const Duration(milliseconds: 20));
      }
      await transport.close();
      await server.close();
    }, (e, _) => stray.add(e));

    expect(stray, isEmpty);
    expect(reported, isTrue);
  }, skip: !Platform.isWindows ? 'named pipes are Windows only' : false, timeout: const Timeout(Duration(seconds: 30)));
}
