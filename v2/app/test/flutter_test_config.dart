import 'dart:async';

import 'package:charon/sync/token_store.dart';

/// Runs before every test file. No test may touch the real Windows Credential Manager or the
/// Keystore: a test of "Erase all data" once deleted the token of a real sync pairing. A fresh
/// empty store in memory is handed to whoever asks for the platform one. The tests of the
/// real store build their own with a name of their own and are not affected.
Future<void> testExecutable(FutureOr<void> Function() testMain) async {
  TokenStore.debugFactory = MemoryTokenStore.new;
  await testMain();
}
