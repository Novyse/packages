import 'dart:convert';
import 'package:http/http.dart' as http;

typedef JsonMap = Map<String, dynamic>;
const opaqueServerIdentity = 'novyse-auth-service';

enum Branch { development, preview, production }

enum Platform { mobile, desktop, web }

String authDomain(Branch branch) => switch (branch) {
      Branch.production => 'auth.novyse.com',
      Branch.preview => 'auth.preview.novyse.com',
      Branch.development => 'auth.dev.novyse.com'
    };

class ApiException implements Exception {
  const ApiException(this.message, this.statusCode, {this.minVersion});
  final String message;
  final int statusCode;
  final String? minVersion;
  @override
  String toString() => message;
}

class AuthApi {
  AuthApi(this.baseUrl, this.client,
      {Map<String, String> headers = const {},
      this.onUpdateRequired,
      this.correlationId})
      : _headers = headers;
  final Uri baseUrl;
  final http.Client client;
  final Map<String, String> _headers;
  final void Function(String? minVersion)? onUpdateRequired;
  final String? Function()? correlationId;
  Future<JsonMap> send(String method, String path,
      {Object? body, Map<String, String> headers = const {}}) async {
    final request = http.Request(method, baseUrl.resolve(path));
    final merged = <String, String>{..._headers, ...headers};
    final id = correlationId?.call();
    if (id != null &&
        id.isNotEmpty &&
        !merged.keys.any((key) => key.toLowerCase() == 'x-correlation-id')) {
      merged['x-correlation-id'] = id;
    }
    request.headers.addAll({'content-type': 'application/json', ...merged});
    if (body != null) request.body = jsonEncode(body);
    final response = await client.send(request);
    final text = await response.stream.bytesToString();
    final data =
        text.isEmpty ? <String, dynamic>{} : jsonDecode(text) as JsonMap;
    if (response.statusCode < 200 || response.statusCode >= 300) {
      final nested = data['data'];
      final rawMinVersion =
          nested is Map ? nested['minVersion'] : data['minVersion'];
      final minVersion = rawMinVersion is String ? rawMinVersion : null;
      if (response.statusCode == 426) {
        onUpdateRequired?.call(minVersion);
      }
      throw ApiException(
          data['message'] as String? ??
              data['error'] as String? ??
              'Request failed (${response.statusCode})',
          response.statusCode,
          minVersion: minVersion);
    }
    return data;
  }
}

Map<String, String> authHeaders(String? token) =>
    token == null ? {} : {'authorization': 'Bearer $token'};
