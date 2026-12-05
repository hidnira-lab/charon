import 'package:charon/sync/token_store.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';

/// The Android side of the token store is `AndroidKeystoreStore.kt`. It answers exactly three
/// method names and says "not implemented" to anything else, which the app sees as a
/// MissingPluginException. The names once differed (`writeToken` here, `write` there), so a
/// phone could pair with the server and then fail to keep the token. This stands in for the
/// Kotlin side with the same three names, so a name that drifts apart fails here.
void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  const channel = MethodChannel('app.charon/secure_storage');
  final stored = <String, String>{};

  setUp(() {
    stored.clear();
    TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger.setMockMethodCallHandler(channel, (call) async {
      final key = (call.arguments as Map)['key'] as String;
      switch (call.method) {
        case 'read':
          return stored[key];
        case 'write':
          stored[key] = (call.arguments as Map)['value'] as String;
          return null;
        case 'delete':
          stored.remove(key);
          return null;
      }
      throw MissingPluginException('No implementation found for method ${call.method} on channel app.charon/secure_storage');
    });
  });
  tearDown(() {
    TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger.setMockMethodCallHandler(channel, null);
  });

  test('the token is written, read back and deleted with the names the Kotlin side answers', () async {
    final store = MethodChannelTokenStore();
    expect(await store.readToken(), isNull);
    await store.writeToken('device-token');
    expect(await store.readToken(), 'device-token');
    await store.deleteToken();
    expect(await store.readToken(), isNull);
  });
}
