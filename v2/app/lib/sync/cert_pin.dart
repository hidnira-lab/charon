import 'dart:io';

import 'package:cryptography/dart.dart';

/// A sync server that has only an IP address cannot have a certificate every device trusts.
/// Its own certificate is used instead, and the SHA-256 fingerprint of that certificate (the
/// pin) travels in the pairing link. A device that has the pin accepts that one certificate
/// and nothing else, whoever signed it, and trusts no certificate authority for that server.

/// The SHA-256 of [der] (a certificate in DER form) as 64 lowercase hex characters.
String certFingerprint(List<int> der) {
  final bytes = const DartSha256().hashSync(der).bytes;
  final out = StringBuffer();
  for (final b in bytes) {
    out.write(b.toRadixString(16).padLeft(2, '0'));
  }
  return out.toString();
}

final _pinShape = RegExp(r'^[0-9a-f]{64}$');

/// The pin in its one form (64 lowercase hex characters), or null when [raw] is not one.
/// Case and the spaces around it are forgiven, nothing else.
String? normalizePin(String? raw) {
  final p = raw?.trim().toLowerCase();
  return p != null && _pinShape.hasMatch(p) ? p : null;
}

/// An HTTP client that accepts the certificate with this [pin] and no other. With no roots
/// trusted, every certificate counts as bad, so the callback is the only way in.
HttpClient pinnedHttpClient(String pin) {
  final client = HttpClient(context: SecurityContext(withTrustedRoots: false));
  client.badCertificateCallback = (cert, host, port) => certFingerprint(cert.der) == pin;
  return client;
}
